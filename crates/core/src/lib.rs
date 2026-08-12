//! Query orchestrator, provider registry, and action dispatcher for lumos
//! (plan §2: "Core").
//!
//! The package name is `launcher` because the import name `core` collides
//! with `std::core`; the crate lives at `crates/core/` per the workspace
//! layout in the architecture plan §3.

use api::{ApiError, ApplicationsApi, Command, CommandProvider, FileSearchApi};
use std::rc::Rc;

mod error;
pub use error::CoreError;

pub struct LauncherCore {
    providers: Vec<Box<dyn CommandProvider>>,
}

impl LauncherCore {
    pub fn new(runtime: Rc<dyn ApplicationsApi>, file_search: Rc<dyn FileSearchApi>) -> Self {
        let providers: Vec<Box<dyn CommandProvider>> = vec![
            Box::new(AppSearchProvider::new(runtime)),
            Box::new(FileSearchProvider::new(file_search)),
        ];
        Self { providers }
    }

    pub fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        let mut commands = Vec::new();
        for p in &self.providers {
            commands.extend(p.query(text, max_results));
        }
        commands.truncate(max_results);
        commands
    }

    pub fn execute_item(&self, id: &str) -> Result<(), CoreError> {
        for p in &self.providers {
            match p.execute(id) {
                Ok(()) => return Ok(()),
                Err(ApiError::ItemNotFound(_)) => {}
                Err(e) => return Err(CoreError::Provider(e.to_string())),
            }
        }
        Err(CoreError::ItemNotFound(id.to_string()))
    }
}

struct AppSearchProvider {
    runtime: Rc<dyn ApplicationsApi>,
}

impl AppSearchProvider {
    fn new(runtime: Rc<dyn ApplicationsApi>) -> Self {
        Self { runtime }
    }
}

impl CommandProvider for AppSearchProvider {
    fn id(&self) -> &'static str {
        "app-search"
    }

    fn name(&self) -> &'static str {
        "Application Search"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.runtime
            .search_apps(text, max_results)
            .unwrap_or_default()
            .into_iter()
            .map(|app| Command {
                id: app.id,
                title: app.name,
                subtitle: app.subtitle,
                icon: None,
                keywords: Vec::new(),
                action: app.exec_path,
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        self.runtime.launch_app(command_id)
    }
}

struct FileSearchProvider {
    runtime: Rc<dyn FileSearchApi>,
}

impl FileSearchProvider {
    fn new(runtime: Rc<dyn FileSearchApi>) -> Self {
        Self { runtime }
    }
}

impl CommandProvider for FileSearchProvider {
    fn id(&self) -> &'static str {
        "file-search"
    }

    fn name(&self) -> &'static str {
        "File Search"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.runtime
            .search_files(text, max_results)
            .unwrap_or_default()
            .into_iter()
            .map(|file| Command {
                id: file.path.clone(),
                title: file.name,
                subtitle: file.path.clone(),
                icon: None,
                keywords: Vec::new(),
                action: file.path,
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        self.runtime.open_file(command_id)
    }
}
