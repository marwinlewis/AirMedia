
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum HwAccelMode {
    #[default]
    Auto,
    D3D11VA,
    D3D12VA,
    Cuda,
    Vulkan,
    DXVA2,
    Software,
}

impl HwAccelMode {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Auto => "Auto (GPU)",
            Self::D3D11VA => "DirectX 11 (D3D11VA)",
            Self::D3D12VA => "DirectX 12 (D3D12VA)",
            Self::Cuda => "NVIDIA NVDEC (CUDA)",
            Self::Vulkan => "Vulkan Video",
            Self::DXVA2 => "DirectX (DXVA2)",
            Self::Software => "Software (CPU)",
        }
    }

    pub fn short_name(&self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::D3D11VA => "D3D11",
            Self::D3D12VA => "D3D12",
            Self::Cuda => "NVDEC",
            Self::Vulkan => "Vulkan",
            Self::DXVA2 => "DXVA2",
            Self::Software => "CPU",
        }
    }

    /// Value of mpv's `hwdec` option for this mode.
    pub fn mpv_value(&self) -> &'static str {
        match self {
            Self::Auto => "auto-safe",
            Self::D3D11VA => "d3d11va",
            Self::D3D12VA => "d3d12va",
            Self::Cuda => "nvdec",
            Self::Vulkan => "vulkan",
            Self::DXVA2 => "dxva2",
            Self::Software => "no",
        }
    }

    pub const ALL: [HwAccelMode; 7] = [
        HwAccelMode::Auto,
        HwAccelMode::D3D11VA,
        HwAccelMode::D3D12VA,
        HwAccelMode::Cuda,
        HwAccelMode::Vulkan,
        HwAccelMode::DXVA2,
        HwAccelMode::Software,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hwdec_mapping() {
        assert_eq!(HwAccelMode::Auto.mpv_value(), "auto-safe");
        assert_eq!(HwAccelMode::D3D11VA.mpv_value(), "d3d11va");
        assert_eq!(HwAccelMode::D3D12VA.mpv_value(), "d3d12va");
        assert_eq!(HwAccelMode::Cuda.mpv_value(), "nvdec");
        assert_eq!(HwAccelMode::Vulkan.mpv_value(), "vulkan");
        assert_eq!(HwAccelMode::Software.mpv_value(), "no");
        assert!(HwAccelMode::ALL.iter().all(|m| !m.mpv_value().is_empty()));
    }
}
