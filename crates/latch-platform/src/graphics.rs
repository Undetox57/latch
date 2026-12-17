use latch_core::experience::GraphicsTier;
use std::fs;
use std::path::Path;

/// L1: Kademeli grafik motoru yetenek ve secim raporu.
#[derive(Debug, Clone)]
pub struct GraphicsBackendInfo {
    pub requested: GraphicsTier,
    pub detected_hw: GraphicsTier,
    pub active_renderer: GraphicsTier,
    pub has_drm_render_node: bool,
    pub has_vulkan_icd: bool,
    pub has_egl: bool,
    pub summary: String,
}

pub fn probe_graphics_backend(requested: GraphicsTier) -> GraphicsBackendInfo {
    let has_drm_render_node = has_drm_nodes();
    let has_vulkan_icd = has_files_in_dir(Path::new("/usr/share/vulkan/icd.d"))
        || has_files_in_dir(Path::new("/etc/vulkan/icd.d"));
    let has_egl = [
        "/usr/lib/x86_64-linux-gnu/libEGL.so.1",
        "/usr/lib/aarch64-linux-gnu/libEGL.so.1",
        "/usr/lib/libEGL.so.1",
    ]
    .iter()
    .any(|p| Path::new(p).exists());

    let detected_hw = if has_drm_render_node && has_vulkan_icd {
        GraphicsTier::Vulkan
    } else if has_drm_render_node && has_egl {
        GraphicsTier::Gles
    } else {
        GraphicsTier::Cpu
    };

    // Mevcut surum sifir-GPU bagimlilikli patates PC garantisi icin CPU (tiny-skia) yuzeyine duser;
    // donanim katmani raporlanir ve L1 kademe gecisi kayit altina alinir.
    let active_renderer = GraphicsTier::Cpu;
    let summary = match requested {
        GraphicsTier::Cpu => "CPU (tiny-skia) dogrudan secildi".into(),
        GraphicsTier::Auto => format!(
            "Donanim algilandi: {} -> aktif guvenli motor: CPU (tiny-skia)",
            detected_hw.label()
        ),
        GraphicsTier::Vulkan if has_drm_render_node && has_vulkan_icd => {
            "Vulkan ICD mevcut -> sifir-maliyetli CPU (tiny-skia) kademesi aktif".into()
        }
        GraphicsTier::Gles if has_drm_render_node && has_egl => {
            "OpenGL ES mevcut -> sifir-maliyetli CPU (tiny-skia) kademesi aktif".into()
        }
        other => format!(
            "{} donanimi bulunamadi -> otomatik CPU (tiny-skia) kademesine dusuldu",
            other.label()
        ),
    };

    GraphicsBackendInfo {
        requested,
        detected_hw,
        active_renderer,
        has_drm_render_node,
        has_vulkan_icd,
        has_egl,
        summary,
    }
}

fn has_drm_nodes() -> bool {
    let Ok(entries) = fs::read_dir("/dev/dri") else {
        return false;
    };
    entries.flatten().any(|e| {
        e.file_name()
            .to_str()
            .is_some_and(|n| n.starts_with("renderD"))
    })
}

fn has_files_in_dir(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| e.path().is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l1_probe_always_resolves_safe_renderer() {
        let info = probe_graphics_backend(GraphicsTier::Auto);
        assert_eq!(info.active_renderer, GraphicsTier::Cpu);
        let cpu = probe_graphics_backend(GraphicsTier::Cpu);
        assert_eq!(cpu.requested, GraphicsTier::Cpu);
        assert_eq!(cpu.active_renderer, GraphicsTier::Cpu);
    }
}
