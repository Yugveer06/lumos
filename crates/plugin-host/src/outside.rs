//! What a script can wait for.

use crate::http::{WebRequest, WebResponse};
use crate::permissions::Permissions;
use crate::speed::SpeedTest;
use protocol::Reply;

#[derive(Debug, Clone)]
pub enum Task {
    Web(WebRequest),
    Speed(SpeedTest),
}

pub enum Answer {
    Web(WebResponse),
    Numbers(Vec<(&'static str, f64)>),
}

impl Task {
    /// Blocks until there is an answer.
    pub fn perform(
        self,
        permissions: &Permissions,
        on_progress: impl Fn(Reply),
    ) -> Result<Answer, String> {
        match self {
            Self::Web(request) => request.send(permissions).map(Answer::Web),
            Self::Speed(test) => test.run(on_progress).map(Answer::Numbers),
        }
    }
}
