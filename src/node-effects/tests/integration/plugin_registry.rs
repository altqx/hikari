use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use hikari_node_effects::{PluginNode, set_plugin_nodes};

static REGISTRY_LOCK: Mutex<()> = Mutex::new(());

pub struct RegisteredPluginNodes {
    _lock: MutexGuard<'static, ()>,
}

impl RegisteredPluginNodes {
    pub fn new(nodes: Vec<PluginNode>) -> Self {
        let lock = REGISTRY_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        set_plugin_nodes(nodes, BTreeMap::new());
        Self { _lock: lock }
    }
}

impl Drop for RegisteredPluginNodes {
    fn drop(&mut self) {
        set_plugin_nodes(Vec::new(), BTreeMap::new());
    }
}
