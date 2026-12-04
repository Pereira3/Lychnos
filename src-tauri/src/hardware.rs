//! Detects CPU, RAM and GPUs so the app can recommend an engine build and models.

use serde::Serialize;
use sysinfo::System;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub name: String,
    pub vendor: Vendor,
    /// Dedicated video memory. Integrated GPUs have little or none and use system RAM instead.
    pub vram_gb: f64,
    pub integrated: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub cpu_name: String,
    pub cpu_cores: usize,
    pub ram_gb: f64,
    pub avx2: bool,
    pub gpus: Vec<Gpu>,
}

impl Hardware {
    /// The GPU worth using: the discrete one with the most memory, else an integrated one.
    pub fn best_gpu(&self) -> Option<&Gpu> {
        let usable = |g: &&Gpu| g.vendor != Vendor::Other;
        self.gpus
            .iter()
            .filter(usable)
            .filter(|g| !g.integrated)
            .max_by(|a, b| a.vram_gb.total_cmp(&b.vram_gb))
            .or_else(|| self.gpus.iter().filter(usable).next())
    }
}

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

pub fn detect() -> Hardware {
    let mut sys = System::new();
    sys.refresh_memory();
    sys.refresh_cpu_all();
    let cpu_name = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .unwrap_or_else(|| "Unknown CPU".into());

    Hardware {
        cpu_name,
        cpu_cores: System::physical_core_count().unwrap_or(sys.cpus().len()),
        ram_gb: round1(sys.total_memory() as f64 / GB),
        avx2: has_avx2(),
        gpus: detect_gpus(),
    }
}

/// RAM free right now (GB), measured fresh each time.
pub fn available_ram_gb() -> f64 {
    let mut sys = System::new();
    sys.refresh_memory();
    sys.available_memory() as f64 / GB
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

#[cfg(target_arch = "x86_64")]
fn has_avx2() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}
#[cfg(not(target_arch = "x86_64"))]
fn has_avx2() -> bool {
    false
}

fn vendor_from_id(id: u32) -> Vendor {
    match id {
        0x10DE => Vendor::Nvidia,
        0x1002 | 0x1022 => Vendor::Amd,
        0x8086 => Vendor::Intel,
        _ => Vendor::Other,
    }
}

/// Uses DXGI (the DirectX adapter list): it only lists GPUs that are present and reports
/// memory sizes correctly (WMI caps them at 4 GB).
#[cfg(windows)]
fn detect_gpus() -> Vec<Gpu> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };

    let mut gpus = Vec::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return gpus;
    };
    let mut i = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(i) } {
        i += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else { continue };
        if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
            continue; // "Microsoft Basic Render Driver"
        }
        let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(128);
        let name = String::from_utf16_lossy(&desc.Description[..len]).trim().to_string();
        let vendor = vendor_from_id(desc.VendorId);
        let vram_gb = round1(desc.DedicatedVideoMemory as f64 / GB);
        // NVIDIA has no integrated GPUs on Windows PCs; Intel/AMD iGPUs reserve < 2 GB.
        let integrated = vendor != Vendor::Nvidia && vram_gb < 2.0;
        if gpus.iter().any(|g: &Gpu| g.name == name) {
            continue;
        }
        gpus.push(Gpu { name, vendor, vram_gb, integrated });
    }
    gpus
}

#[cfg(not(windows))]
fn detect_gpus() -> Vec<Gpu> {
    Vec::new() // Linux support comes later.
}
