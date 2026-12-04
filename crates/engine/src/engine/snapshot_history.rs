//! Provider-native observation history; separate from local scene recall.
use super::*;
use openfader_core::snapshot_history::{SnapshotCursor, SnapshotHistoryBatch};

impl Engine {
    /// Read the provider's retained changes. Source cursors detect reconnects;
    /// this epoch check prevents returning a retired driver's batch after a switch.
    pub async fn snapshot_history(&self, cursor: Option<&SnapshotCursor>) -> SnapshotHistoryBatch {
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let driver = self.active_driver();
        let batch = self.drv(&driver).snapshot_history(cursor).await;
        if self.connection_gen.load(Ordering::Acquire) != epoch || self.active_driver() != driver {
            return SnapshotHistoryBatch::unavailable("Mixer session changed during history read");
        }
        batch
    }

    /// Wakeup hint only: read snapshot_history with the saved cursor after each
    /// notification. Changes are retained in the provider log, never in this watch.
    /// Re-subscribe after a connection change; the old receiver closes with its session.
    pub async fn subscribe_snapshot_history(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        let epoch = self.connection_gen.load(Ordering::Acquire);
        let driver = self.active_driver();
        let subscription = self.drv(&driver).subscribe_snapshot_history().await;
        if self.connection_gen.load(Ordering::Acquire) != epoch || self.active_driver() != driver {
            return None;
        }
        subscription
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn optional_history_remains_unavailable_and_adapter_preserves_provider_reason() {
        let engine = Engine::new(EngineConfig::default());
        let sim = engine.snapshot_history(None).await;
        assert_eq!(sim.status, "unavailable");
        assert!(sim.events.is_empty());
        assert!(engine.subscribe_snapshot_history().await.is_none());
        let dl = engine.drv("dl32s").snapshot_history(None).await;
        assert_eq!(dl.status, "unavailable");
        assert!(dl.unavailable_reason.unwrap().contains("disconnected"));
        for provider in ["xair", "x32", "wing"] {
            let batch = engine.drv(provider).snapshot_history(None).await;
            assert!(batch.unavailable_reason.unwrap().contains("unsupported"));
            assert!(batch.events.is_empty());
        }
    }
}
