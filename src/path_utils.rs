use std::path::PathBuf;

/// 获取 serialAI 应用程序的工作基准目录 (Base Directory)
///
/// 解决的核心问题：
/// 1. `cargo run` 启动时，工作目录为工作区根目录（如 `d:\software\serialAI`）
/// 2. 直接双击 `target\debug\serialAI.exe` 或 `target\release\serialAI.exe` 时，
///    系统默认工作目录为 `target\debug` 或 `target\release`，导致读写的 `config.json` 发生割裂。
///
/// 归一策略：
/// - 若程序位于 Cargo 编译目录（路径中包含 `target` 且上级目录存在 `Cargo.toml`），
///   自动将基准目录归一为该工作区根目录（即 `Cargo.toml` 所在目录）。
/// - 若作为独立绿色程序打包分发（上级无 `Cargo.toml`），则以 `serialAI.exe` 所在目录为基准。
/// - 发生任何异常时，安全回退到当前工作目录 (`.`)。
pub fn get_app_base_dir() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            // 检查路径中是否包含 target 目录组件（开发调试构建）
            let is_in_target = exe_path.components().any(|c| c.as_os_str() == "target");
            if is_in_target {
                for ancestor in exe_dir.ancestors() {
                    if ancestor.join("Cargo.toml").exists() {
                        return ancestor.to_path_buf();
                    }
                }
            }
            // 独立打包发布形态：以 exe 所在目录为基准
            return exe_dir.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// 获取全局唯一的 config.json 绝对路径
pub fn get_config_path() -> PathBuf {
    get_app_base_dir().join("config.json")
}

/// 获取前端静态资源 web 目录路径
pub fn get_web_dir() -> PathBuf {
    get_app_base_dir().join("web")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_base_dir_resolution() {
        let base_dir = get_app_base_dir();
        assert!(base_dir.exists(), "Base dir should exist: {:?}", base_dir);
        let config_path = get_config_path();
        println!("Resolved config path: {:?}", config_path);
        assert_eq!(config_path.file_name().unwrap(), "config.json");
    }
}

