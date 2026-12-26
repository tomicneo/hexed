//! Stands in where there is no debugger yet.
use super::*;

pub struct Session(Arc<View>);

impl Session {
    pub fn launch(_what: Launch, _breakpoints: Vec<Breakpoint>, _wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(View { status: Status::Failed("Debugging is not available on this system".into()), ..Default::default() }))
    }
    pub fn attach(_pid: u32, _breakpoints: Vec<Breakpoint>, _wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::launch(Launch::default(), vec![], || {})
    }
    pub fn look(_pid: u32, _wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(View { status: Status::Failed("Looking at a program is not available on this system".into()), looks: true, ..Default::default() }))
    }
    /// The latest state. Cheap.
    pub fn view(&self) -> Arc<View> {
        self.0.clone()
    }
    /// Everything that happened since the last call.
    pub fn take(&self) -> Batch {
        Batch::default()
    }
    pub fn recording(&self) -> Option<Arc<recording::Recording>> {
        None
    }
    pub fn handle(&self, _value: u64) -> Option<String> {
        None
    }
    pub fn send(&self, _command: Command) {}
    pub fn writing(&self) -> bool {
        false
    }
    pub fn memory(&self) -> SharedMemory {
        Arc::new(())
    }
}

pub fn processes() -> Vec<Process> {
    vec![]
}
