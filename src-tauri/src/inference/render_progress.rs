//! UI telemetry only. Scoped to the blocking render thread; never changes audio or chunk boundaries.
use std::{cell::RefCell, sync::Arc};

#[derive(Clone, Copy)]
pub struct Step {
    pub stage: &'static str,
    pub completed: f32,
    pub pass: usize,
    pub passes: usize,
    pub chunk: usize,
    pub chunks: usize,
}

pub type Reporter = Arc<dyn Fn(Step) + Send + Sync>;
#[derive(Clone)]
struct Context { reporter: Reporter, pass: usize, passes: usize }
thread_local! { static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) }; }

pub struct Scope(Option<Context>);
impl Drop for Scope {
    fn drop(&mut self) { CONTEXT.with(|c| *c.borrow_mut() = self.0.take()); }
}
pub fn install(reporter: Reporter, passes: usize) -> Scope {
    Scope(CONTEXT.with(|c| c.replace(Some(Context { reporter, pass: 1, passes: passes.max(1) }))))
}
pub fn set_pass(pass: usize) {
    CONTEXT.with(|c| { if let Some(ctx) = c.borrow_mut().as_mut() { ctx.pass = pass; } });
}
pub fn report(stage: &'static str, fraction: f32, chunk: usize, chunks: usize) {
    let context = CONTEXT.with(|c| c.borrow().clone());
    if let Some(ctx) = context {
        (ctx.reporter)(Step {
            stage, completed: fraction.clamp(0.0, 1.0),
            pass: ctx.pass, passes: ctx.passes, chunk, chunks,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[test]
    fn passes_and_scope_do_not_leak_to_next_render() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        {
            let _scope = install(Arc::new(move |step| sink.lock().unwrap().push(step)), 3);
            report("decode", 0.5, 1, 2);
            set_pass(2);
            report("features", 0.0, 1, 2);
        }
        report("decode", 1.0, 2, 2);
        let steps = events.lock().unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].completed, 0.5);
        assert_eq!(steps[1].completed, 0.0);
        assert_eq!(steps[1].pass, 2);
    }
}
