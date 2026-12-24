//! Who asked for the recalls that run. A recall mutes and opens channels, so
//! one that ends half way is worse than either scene. When the device that
//! asked for it is gone, the recall goes on with the rights that the device had
//! at that moment. A stop, or a right that is taken away, still ends it, also
//! when the device is gone by then.
use super::*;

#[derive(Default)]
struct Order {
    running: usize,
    /// The device was sent away, and what it asked for ends too.
    stopped: bool,
    /// The rights of a device that is gone, and their revision.
    left: Option<(Policy, u64)>,
}

#[derive(Default)]
pub(in crate::engine) struct RecallOrders(std::sync::Mutex<HashMap<String, Order>>);

/// Held as long as the recall runs, with the levels that are on their way.
pub(in crate::engine) struct Ordered {
    orders: Arc<RecallOrders>,
    writer: String,
}

impl Drop for Ordered {
    fn drop(&mut self) {
        let mut orders = self.orders.0.lock().unwrap();
        let Some(order) = orders.get_mut(&self.writer) else {
            return;
        };
        order.running -= 1;
        if order.running == 0 {
            orders.remove(&self.writer);
        }
    }
}

impl RecallOrders {
    pub(in crate::engine) fn begin(self: &Arc<Self>, writer: &str) -> Ordered {
        let mut orders = self.0.lock().unwrap();
        orders.entry(writer.to_owned()).or_default().running += 1;
        Ordered {
            orders: Arc::clone(self),
            writer: writer.to_owned(),
        }
    }

    /// Called while the client list is locked, so that nobody finds the device
    /// in neither place.
    pub(in crate::engine) fn leaves(&self, writer: &str, policy: Policy, revision: Option<u64>) {
        if let Some(order) = self.0.lock().unwrap().get_mut(writer) {
            order.left = revision.map(|revision| (policy, revision));
        }
    }

    fn stop(&self, writer: &str) {
        if let Some(order) = self.0.lock().unwrap().get_mut(writer) {
            order.stopped = true;
        }
    }

    fn stopped(&self, writer: &str) -> bool {
        let orders = self.0.lock().unwrap();
        orders.get(writer).is_some_and(|order| order.stopped)
    }

    fn runs(&self, writer: &str) -> bool {
        let orders = self.0.lock().unwrap();
        orders.get(writer).is_some_and(|order| !order.stopped)
    }

    /// The rights of a device that is gone and whose recall goes on.
    pub(in crate::engine) fn kept(&self, writer: &str) -> Option<(Policy, u64)> {
        let orders = self.0.lock().unwrap();
        let order = orders.get(writer).filter(|order| !order.stopped)?;
        order.left.clone()
    }
}

impl Engine {
    /// End the recalls of a client that was sent away. One that is only gone
    /// needs no call: its recall goes on.
    pub fn stop_recalls(&self, writer: &str) {
        self.recall_orders.stop(writer);
    }

    /// Whether something that this client recalled still goes on.
    pub fn recall_runs(&self, writer: &str) -> bool {
        self.recall_orders.runs(writer)
    }

    /// The revision of the rights that a recall of this client runs with.
    pub(in crate::engine) fn recall_revision(&self, writer: &str) -> Option<u64> {
        if self.recall_orders.stopped(writer) {
            return None;
        }
        self.client_policy_revision(writer)
            .or_else(|| self.recall_orders.kept(writer).map(|(_, revision)| revision))
    }
}
