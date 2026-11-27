use crate::paper::{models::PassModels, PassId};
pub use crate::base::domain::{PaperMember, PaperMembers};

pub fn expected_model(models: &PassModels, pass: PassId) -> Option<String> {
    match pass {
        PassId::AstraDraft => None,
        _ => Some(models.get(pass).to_owned()),
    }
}
