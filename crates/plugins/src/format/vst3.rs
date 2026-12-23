use super::{Module, Result};
use std::path::Path;

pub fn load(_path: &Path) -> Result<Box<dyn Module>> {
    Err("not built yet".into())
}
