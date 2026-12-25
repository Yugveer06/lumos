//! Reads what a plugin returned, and says what is wrong with it.

use mlua::{Function, Table, Value};
use protocol::{Action, Effect, Fact, Item, Reply, Told};

const MAX_ITEMS: usize = 500;

type MakeEffect = fn(String) -> Effect;

/// The functions behind the actions of each item.
pub type Functions = Vec<Vec<Option<Function>>>;

pub fn read_items(value: Value) -> Result<(Vec<Item>, Functions), String> {
    let list = match value {
        Value::Nil => return Ok((Vec::new(), Vec::new())),
        Value::Table(list) => list,
        other => {
            return Err(format!(
                "a list of items was expected, not {}",
                name_of(&other)
            ));
        }
    };
    list.sequence_values::<Value>()
        .take(MAX_ITEMS)
        .enumerate()
        .map(|(index, value)| {
            let value = value.map_err(|e| e.to_string())?;
            read_item(value).map_err(|e| format!("item {}: {e}", index + 1))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|items| items.into_iter().unzip())
}

fn read_item(value: Value) -> Result<(Item, Vec<Option<Function>>), String> {
    let Value::Table(table) = value else {
        return Err(format!("is a {}, not a table", name_of(&value)));
    };
    let title = text(&table, "title")?.ok_or("has no title")?;
    let mut actions = Vec::new();
    let mut functions = Vec::new();
    if let Some(listed) = list(&table, "actions")? {
        for (index, action) in listed.sequence_values::<Table>().enumerate() {
            let action = action.map_err(|_| format!("action {} is no table", index + 1))?;
            let (action, function) =
                read_action(&action).map_err(|e| format!("action {}: {e}", index + 1))?;
            actions.push(action);
            functions.push(function);
        }
    } else if let Some((effect, function)) = read_effect(&table)? {
        actions.push(Action {
            title: usual_title(&effect).to_string(),
            shortcut: None,
            confirm: text(&table, "confirm")?,
            effect,
        });
        functions.push(function);
    }
    let facts = match list(&table, "facts")? {
        Some(facts) => facts
            .sequence_values::<Table>()
            .map(|fact| {
                let fact = fact.map_err(|_| "a fact is no table".to_string())?;
                Ok(Fact {
                    label: text(&fact, "label")?.ok_or("a fact has no label")?,
                    value: text(&fact, "value")?.unwrap_or_default(),
                })
            })
            .collect::<Result<_, String>>()?,
        None => Vec::new(),
    };
    let item = Item {
        id: text(&table, "id")?,
        title,
        subtitle: text(&table, "subtitle")?.unwrap_or_default(),
        kind: text(&table, "kind")?.unwrap_or_default(),
        icon: text(&table, "icon")?,
        section: text(&table, "section")?,
        text: text(&table, "text")?,
        facts,
        actions,
    };
    Ok((item, functions))
}

fn read_action(table: &Table) -> Result<(Action, Option<Function>), String> {
    let (effect, function) = read_effect(table)?
        .ok_or("does nothing; give it open, copy, paste, reveal, launch or run")?;
    let title = text(table, "title")?.unwrap_or_else(|| usual_title(&effect).to_string());
    let action = Action {
        title,
        shortcut: text(table, "shortcut")?,
        confirm: text(table, "confirm")?,
        effect,
    };
    Ok((action, function))
}

/// What a function returned that ran as an action or command, and the function
/// that what it offers next would run.
pub fn read_outcome(value: &Value) -> Result<(Reply, Option<Function>), String> {
    let table = match value {
        Value::Nil => return Ok((Reply::Done(Effect::Close), None)),
        Value::String(name) if name == "reload" => {
            return Ok((Reply::Done(Effect::Reload), None));
        }
        Value::Table(table) => table,
        other => {
            return Err(format!(
                "nothing, \"reload\" or a table was expected, not {}",
                name_of(other)
            ));
        }
    };
    let done = text(table, "done")?.map(|text| (text, false));
    let told = match done {
        Some(done) => Some(done),
        None => text(table, "failed")?.map(|text| (text, true)),
    };
    if let Some((words, is_failure)) = told {
        let offered = match self::value(table, "action")? {
            None => None,
            Some(Value::Table(action)) => {
                Some(read_action(&action).map_err(|e| format!("action: {e}"))?)
            }
            Some(other) => return Err(format!("action must be a table, not {}", name_of(&other))),
        };
        let (next, function) = offered.map_or((None, None), |(next, run)| (Some(next), run));
        let told = Told {
            text: words,
            is_failure,
            next,
        };
        return Ok((Reply::Told(told), function));
    }
    match read_effect(table)? {
        Some((_, Some(_))) => Err("an action cannot return another function".to_string()),
        Some((effect, None)) => Ok((Reply::Done(effect), None)),
        None => Ok((Reply::Done(Effect::Close), None)),
    }
}

fn read_effect(table: &Table) -> Result<Option<(Effect, Option<Function>)>, String> {
    if let Some(function) = value(table, "run")? {
        return match function {
            Value::Function(function) => Ok(Some((Effect::Call, Some(function)))),
            _ => Err("run must be a function".to_string()),
        };
    }
    if let Some(launch) = list(table, "launch")? {
        let mut words = launch.sequence_values::<Value>().map(|word| {
            word.map_err(|e| e.to_string())
                .and_then(|word| as_text(&word, "launch"))
        });
        let program = words.next().ok_or("launch names no program")??;
        let arguments = words.collect::<Result<_, _>>()?;
        return Ok(Some((Effect::Launch { program, arguments }, None)));
    }
    let effects: [(&str, MakeEffect); 4] = [
        ("open", Effect::OpenUrl),
        ("paste", Effect::Paste),
        ("copy", Effect::Copy),
        ("reveal", Effect::Reveal),
    ];
    for (key, effect) in effects {
        if let Some(text) = text(table, key)? {
            return Ok(Some((effect(text), None)));
        }
    }
    Ok(None)
}

fn usual_title(effect: &Effect) -> &'static str {
    match effect {
        Effect::OpenUrl(_) => "Open in Browser",
        Effect::Copy(_) => "Copy",
        Effect::Paste(_) => "Paste",
        Effect::Reveal(_) => "Show in Folder",
        Effect::Launch { .. } => "Open",
        Effect::Call | Effect::Close | Effect::Reload => "Run",
    }
}

/// Scripts know only one kind of number.
fn name_of(value: &Value) -> &'static str {
    match value {
        Value::Integer(_) => "number",
        other => other.type_name(),
    }
}

fn value(table: &Table, key: &str) -> Result<Option<Value>, String> {
    let value: Value = table.get(key).map_err(|e| e.to_string())?;
    Ok((!value.is_nil()).then_some(value))
}

fn list(table: &Table, key: &str) -> Result<Option<Table>, String> {
    match value(table, key)? {
        None => Ok(None),
        Some(Value::Table(list)) => Ok(Some(list)),
        Some(other) => Err(format!("{key} must be a list, not {}", name_of(&other))),
    }
}

fn text(table: &Table, key: &str) -> Result<Option<String>, String> {
    value(table, key)?
        .map(|value| as_text(&value, key))
        .transpose()
}

fn as_text(value: &Value, key: &str) -> Result<String, String> {
    match value {
        Value::String(text) => Ok(text.to_string_lossy()),
        Value::Integer(number) => Ok(number.to_string()),
        Value::Number(number) => Ok(number.to_string()),
        other => Err(format!("{key} must be a text, not {}", name_of(other))),
    }
}
