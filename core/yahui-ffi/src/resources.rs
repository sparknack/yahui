//! Read-only machine resources, carried as the protocol's JSON snapshot.
use crate::{client::YahuiClient, error::FfiError};
use std::sync::Arc;
use yahui_protocol::MachineId;

#[uniffi::export]
impl YahuiClient {
    pub async fn machine_resources(self: Arc<Self>, machine_id: String) -> Result<Option<String>, FfiError> {
        let client = self.inner_client().clone();
        self.rt().run(async move {
            client.machine_resources(&MachineId::from(machine_id)).await
                .map(|sample| sample.map(|s| serde_json::to_string(&s).expect("resource snapshot serializes")))
                .map_err(FfiError::from)
        }).await?
    }
}
