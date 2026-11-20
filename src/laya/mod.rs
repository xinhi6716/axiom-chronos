pub mod ort;
pub mod tokenizer;
pub mod infer;
pub mod router;
pub mod curate;
pub mod train;
pub mod shadow;
pub mod pipeline;
mod distill;

use std::path::PathBuf;

#[track_caller]
pub fn home_from_env() -> crate::base::Res<PathBuf> {
    crate::base::data_home()
}

pub use crate::base::laya_dir;
pub(crate) use distill::install_receipt_reader;
