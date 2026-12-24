//! Writes that need not wait for each other.
use futures::{future::BoxFuture, stream::StreamExt};
use std::sync::Mutex;

/// One write, or several that depend on each other.
pub(crate) type Step<'a> = BoxFuture<'a, anyhow::Result<()>>;

/// Run this many lanes at the same time, and the steps of each in order. After
/// a failure no new step starts. Those under way still get their confirmation,
/// so that nothing reaches the mixer after the caller went on.
pub(crate) async fn side_by_side(lanes: Vec<Vec<Step<'_>>>, at_once: usize) -> anyhow::Result<()> {
    let failure = Mutex::new(None);
    let mut work = Vec::<BoxFuture<'_, ()>>::with_capacity(lanes.len());
    for lane in lanes {
        let failure = &failure;
        work.push(Box::pin(async move {
            for step in lane {
                if failure.lock().unwrap().is_some() {
                    return;
                }
                if let Err(error) = step.await {
                    failure.lock().unwrap().get_or_insert(error);
                }
            }
        }));
    }
    futures::stream::iter(work)
        .buffer_unordered(at_once.max(1))
        .collect::<()>()
        .await;
    failure.into_inner().unwrap().map_or(Ok(()), Err)
}
