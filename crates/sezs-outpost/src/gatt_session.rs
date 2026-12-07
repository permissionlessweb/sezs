//! btleplug session. Compiled only with `--features gatt`.
//!
//! `probe_adapters` names adapters and returns. `serve` scans for the
//! zcinti service and connects only to the id the desk selected. Neither
//! function runs unless the binary is asked.
use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter};
use btleplug::platform::Manager;
use futures::stream::StreamExt;
use std::time::Duration;
use uuid::Uuid;

use crate::gatt::{GattCentral, TICKET_CHARACTERISTIC_UUID, ZCINTI_SERVICE_UUID};

fn service_uuid() -> Uuid {
    Uuid::parse_str(ZCINTI_SERVICE_UUID).expect("zcinti service uuid")
}

fn ticket_uuid() -> Uuid {
    Uuid::parse_str(TICKET_CHARACTERISTIC_UUID).expect("ticket characteristic uuid")
}

pub async fn probe_adapters() -> Result<Vec<String>, String> {
    let manager = Manager::new().await.map_err(|err| err.to_string())?;
    let adapters = manager.adapters().await.map_err(|err| err.to_string())?;
    if adapters.is_empty() {
        return Err("no bluetooth adapter".into());
    }
    let mut names = Vec::with_capacity(adapters.len());
    for adapter in adapters {
        let info = adapter
            .adapter_info()
            .await
            .map_err(|err| err.to_string())?;
        names.push(info);
    }
    Ok(names)
}

/// Discover peripherals advertising the zcinti service. Connect only
/// when [`GattCentral::connect_request`] matches one of them, then
/// subscribe to TICKET notifications.
pub async fn serve(central: GattCentral) -> Result<(), String> {
    if !central.scan_armed() {
        return Err("scan is off".into());
    }
    let manager = Manager::new().await.map_err(|err| err.to_string())?;
    let adapters = manager.adapters().await.map_err(|err| err.to_string())?;
    let Some(adapter) = adapters.into_iter().next() else {
        return Err("no bluetooth adapter".into());
    };
    adapter
        .start_scan(ScanFilter {
            services: vec![service_uuid()],
        })
        .await
        .map_err(|err| err.to_string())?;
    loop {
        let peripherals = adapter.peripherals().await.map_err(|err| err.to_string())?;
        let wanted = central.connect_request();
        for peripheral in peripherals {
            let id = peripheral.id().to_string();
            let props = peripheral
                .properties()
                .await
                .map_err(|err| err.to_string())?;
            let label = props
                .as_ref()
                .and_then(|p| p.local_name.clone())
                .unwrap_or_else(|| id.clone());
            central.note_discovered(&id, &label);
            if wanted.as_deref() != Some(id.as_str()) {
                continue;
            }
            peripheral.connect().await.map_err(|err| err.to_string())?;
            peripheral
                .discover_services()
                .await
                .map_err(|err| err.to_string())?;
            central.note_connected(&id);
            let ticket = peripheral
                .characteristics()
                .into_iter()
                .find(|c| c.uuid == ticket_uuid());
            let Some(characteristic) = ticket else {
                return Err("peripheral has no TICKET characteristic".into());
            };
            peripheral
                .subscribe(&characteristic)
                .await
                .map_err(|err| err.to_string())?;
            let mut notes = peripheral
                .notifications()
                .await
                .map_err(|err| err.to_string())?;
            while let Some(note) = notes.next().await {
                if note.uuid == ticket_uuid() {
                    central.push_notify(&id, &note.value);
                }
            }
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}
