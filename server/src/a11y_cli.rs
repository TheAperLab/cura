use ::a11y_cli::{
    action, connection,
    refs::RefEntry,
    snapshot::{self, SnapshotItem},
};
use atspi::{AccessibilityConnection, Role, proxy::accessible::AccessibleProxy};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, future::Future, time::Duration};
use tokio::{runtime::Builder, time::timeout};
use uuid::Uuid;

#[derive(Default)]
pub struct Client {
    latest: Option<SnapshotTargets>,
}

struct SnapshotTargets {
    id: String,
    address: String,
    targets: HashMap<String, RefEntry>,
}

#[derive(Serialize)]
pub struct Snapshot {
    snapshot_id: String,
    truncated: bool,
    items: Vec<SnapshotItem>,
}

#[derive(Deserialize)]
pub struct ActionRequest {
    snapshot_id: String,
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Action {
    Click,
    Type { text: String },
    Fill { text: String },
}

impl Client {
    pub fn snapshot(&mut self, limit: u32) -> Result<Snapshot, String> {
        let (snapshot, targets) = run_with_timeout(async {
            let address = connection::session_bus_address()
                .await
                .map_err(|err| err.to_string())?;
            let conn = connect_to_bus(&address).await?;
            let result = snapshot::collect(&conn, limit as usize)
                .await
                .map_err(|err| format!("Cannot collect the accessibility snapshot: {err:#}"))?;

            let id = Uuid::new_v4().to_string();
            let snapshot = Snapshot {
                snapshot_id: id.clone(),
                truncated: result.truncated,
                items: result.entries.iter().map(SnapshotItem::from).collect(),
            };
            let targets = result
                .entries
                .into_iter()
                .map(|entry| (entry.ref_id.clone(), entry))
                .collect();
            Ok((
                snapshot,
                SnapshotTargets {
                    id,
                    address,
                    targets,
                },
            ))
        })?;
        self.latest = Some(targets);
        Ok(snapshot)
    }

    pub fn act(&self, request: &ActionRequest, allow_terminal_edit: bool) -> Result<(), String> {
        let snapshot = self
            .latest
            .as_ref()
            .filter(|latest| latest.id == request.snapshot_id)
            .ok_or("Snapshot expired or missing. Call get_accessibility_snapshot again.")?;
        let target = snapshot
            .targets
            .get(&request.reference)
            .ok_or("Unknown element ref for this snapshot.")?;

        run_with_timeout(async {
            let address = connection::session_bus_address()
                .await
                .map_err(|err| err.to_string())?;
            if address != snapshot.address {
                return Err("Desktop accessibility bus changed. Take a new snapshot.".into());
            }

            let conn = connect_to_bus(&address).await?;
            let object = target.to_object_ref().map_err(|err| err.to_string())?;
            let node = connection::accessible_for(&conn, &object)
                .await
                .map_err(|err| err.to_string())?;
            if !allow_terminal_edit {
                check_terminal_ancestry(&conn, &node).await?;
            }

            match &request.action {
                Action::Click => action::click_element(&conn, &node, false).await.map(|_| ()),
                Action::Type { text } => action::type_in_element(&conn, &node, text, false).await,
                Action::Fill { text } => action::fill_element(&conn, &node, text).await,
            }
            .map_err(|err| format!("AT-SPI action failed: {err:#}"))
        })
    }
}

fn run_with_timeout<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    runtime.block_on(async {
        timeout(Duration::from_secs(15), work).await.map_err(|_| {
            "Accessibility request timed out. Check the desktop before retrying.".to_owned()
        })?
    })
}

async fn connect_to_bus(address: &str) -> Result<AccessibilityConnection, String> {
    let address = address
        .parse::<atspi::zbus::Address>()
        .map_err(|err| err.to_string())?;
    AccessibilityConnection::from_address(address)
        .await
        .map_err(|err| format!("Cannot connect to the desktop AT-SPI bus: {err}"))
}

async fn check_terminal_ancestry(
    conn: &AccessibilityConnection,
    node: &AccessibleProxy<'_>,
) -> Result<(), String> {
    let mut current = node.clone();
    for _ in 0..64 {
        match current.get_role().await.map_err(|err| err.to_string())? {
            Role::Terminal => return Err("Input rejected: target is in a terminal.".into()),
            Role::Application | Role::DesktopFrame => return Ok(()),
            _ => {}
        }
        let parent = current.parent().await.map_err(|err| err.to_string())?;
        if parent.name_as_str().is_none() {
            return Ok(());
        }
        current = connection::accessible_for(conn, &parent)
            .await
            .map_err(|err| err.to_string())?;
    }
    Err("Cannot check the target's accessibility ancestry.".into())
}
