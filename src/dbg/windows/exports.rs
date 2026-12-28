//! What a loaded module offers by name, for the engine.
use super::engine::Engine;
pub use crate::dbg::exports::Exports;
use crate::dbg::{Memory, exports};
use std::rc::Rc;

impl Engine {
    /// The exports of the module at `base`.
    pub fn exports(&mut self, base: u64) -> Rc<Exports> {
        let remote = &self.shared.remote;
        self.exports.entry(base).or_insert_with(|| Exports::read(&|rva, out| remote.read(base + rva, out)).into()).clone()
    }

    /// Where the export `name` of a module is, in whichever module it really is. `Ok(None)` while the
    /// module has not loaded, an error is a sentence for the user.
    pub fn export(&mut self, module: &str, name: &str) -> Result<Option<u64>, String> {
        let modules = self.view.modules.clone();
        exports::find(&modules, &mut |base| self.exports(base), module, name)
    }
}
