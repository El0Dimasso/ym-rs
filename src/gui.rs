//! Compatibility wrapper: the GUI lives in `crate::ui`.

pub fn run(token: &str) -> Result<(), String> {
    crate::ui::run(token)
}
