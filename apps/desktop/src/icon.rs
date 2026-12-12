//! 应用图标：直接使用 assets 下的 PNG，避免代码里再维护一套手绘图形。

use eframe::egui::IconData;
use std::path::Path;

const ICON_1024: &[u8] = include_bytes!("../assets/freedb-icon-1024.png");
const ICON_256: &[u8] = include_bytes!("../assets/freedb-icon-256.png");

#[allow(dead_code)] // 与 export-icon 共用本模块，各自只用到其中一个函数
pub fn app_icon_data(size: u32) -> IconData {
    let bytes = if size <= 256 { ICON_256 } else { ICON_1024 };
    let image = image::load_from_memory(bytes)
        .expect("内置图标必须是有效 PNG")
        .to_rgba8();
    let image = if image.width() == size {
        image
    } else {
        image::imageops::resize(&image, size, size, image::imageops::FilterType::Lanczos3)
    };
    IconData {
        rgba: image.into_raw(),
        width: size,
        height: size,
    }
}

#[allow(dead_code)] // 与 freedb 主程序共用本模块，各自只用到其中一个函数
pub fn export_icon_png(path: impl AsRef<Path>, size: u32) -> Result<(), image::ImageError> {
    let path = path.as_ref();
    // 常用尺寸直接写原始文件，避免重新编码影响压缩率
    match size {
        1024 => return std::fs::write(path, ICON_1024).map_err(image::ImageError::IoError),
        256 => return std::fs::write(path, ICON_256).map_err(image::ImageError::IoError),
        _ => {}
    }
    let source = image::load_from_memory(ICON_1024)?.to_rgba8();
    let resized =
        image::imageops::resize(&source, size, size, image::imageops::FilterType::Lanczos3);
    resized.save(path)
}
