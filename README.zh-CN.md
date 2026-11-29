# VideoSR

[English](README.md) | **简体中文**

面向 Apple Silicon macOS 与 Windows x64 的本地视频超分与补帧桌面应用，采用全新界面，并在 macOS 上使用原生 CoreML 引擎。

所有处理都在你的电脑上完成。没有账号、激活服务器、水印或遥测。

## 功能

- **超分**：使用 Real-ESRGAN 模型，支持 2x/3x/4x。
- **补帧**：使用 RIFE v4.6，支持 2x/3x/4x 帧率。
- **防抖**：两遍 vid.stab 分析，稳定抖动画面。
- **批量队列**：逐任务进度、日志、重试与打开输出目录。
- **预设**：内置六套，也可保存自己的预设。
- **细节强度**：超分后做对比度自适应锐化，缓解 GAN 模型的磨皮感。
- **前后对比预览**：可拖动分割线与时间轴。
- **模型管理**：安装、修复、删除，以及下载清单。
- **中英文界面**：首次启动跟随系统语言。
- **macOS 原生加速**：CoreML ML Program（神经引擎/GPU/CPU）。
- **ncnn Vulkan**：macOS 上的后备引擎，Windows 上的默认引擎。

## 处理流程

```text
输入 ──► ffprobe ──► [vid.stab 分析]
                         │
                         ▼
                 ffmpeg 提取 PNG 帧
                         │
                         ▼
          Real-ESRGAN（CoreML 或 ncnn）   （可选，scale > 1）
                         │
                         ▼
                 RIFE ncnn（可选）          （interp > 1）
                         │
                         ▼
        ffmpeg + libx264 CRF N + 原音频
```

临时帧存放在应用缓存目录，任务结束（无论成功、失败还是取消）后都会删除；开启「保留临时帧」则保留。异常退出遗留的目录会在下次启动时清理。任务日志写入应用日志目录，可从状态栏打开。

## 环境要求

- Apple Silicon 上的 macOS 13+，或 Windows 10/11 x64。
- 构建需要 Node.js 20+ 与稳定版 Rust。
- ncnn 引擎需要支持 Vulkan 的显卡；CoreML 在 Apple Silicon 上使用神经引擎。

## 构建（macOS）

```bash
npm install
./scripts/prepare-macos.sh      # 下载/构建 sidecar，编译 CoreML 组件
npm run dev                     # 开发窗口
npm run build:mac               # 在 src-tauri/target/.../bundle 生成 .app 与 .dmg
```

`prepare-macos.sh` 会构建带 libx264、libvidstab 和 zlib 的静态 FFmpeg 8.1.2。首次运行需要几分钟；之后会复用 `.build/` 与 `src-tauri/binaries/`。

## 构建（Windows）

在安装好 Rust 与 Node 的 Windows 机器上：

```powershell
npm install
pwsh scripts/prepare-windows.ps1
npm run build:win
```

脚本会下载 FFmpeg essentials、上游 Real-ESRGAN 与 RIFE ncnn 包，按 Tauri 的 sidecar 命名重命名可执行文件，并把 OpenMP 运行时 DLL 放到 `src-tauri/resources/win/`。

仓库还包含 GitHub Actions 工作流（`.github/workflows/build.yml`），用于构建两个平台并上传 DMG 与 NSIS 安装包。

## 开发

```bash
npm install
npm run dev            # 开发窗口
npm run check          # ESLint + Prettier 检查 + Node 单元测试
npm run test:rust      # Rust 单元测试
npm run check:rust     # rustfmt --check + clippy -D warnings
```

单元测试覆盖流水线中的纯逻辑：设置归一化、预设合并、模型解析与引擎选择、文件名模板、帧重编号、ffmpeg 参数转义、下载校验与 zip 解包、GPU JSON 解析，以及语言键一致性。开发过程中会用 Playwright 跑界面冒烟测试，但它需要下载浏览器，因此不放进 CI。

CI（`.github/workflows/ci.yml`）在每次 push 与 pull request 时运行：

- `frontend`：Node 20，`npm ci`，然后 `npm run check`。
- `rust`：macOS runner，`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`。

`build.yml` 负责打包，在推送到 `main`、版本 tag 和手动触发时运行。

## 模型

模型存放在 `src-tauri/resources/models/<model-id>/`，当前版本随应用内置：

| 模型                      | 类型 | 引擎          | 原生倍数 |
| ------------------------- | ---- | ------------- | -------- |
| `realesr-animevideov3`    | 超分 | CoreML + ncnn | 2/3/4    |
| `realesr-general-x4v3`    | 超分 | CoreML        | 4        |
| `realesrgan-x4plus`       | 超分 | CoreML + ncnn | 4        |
| `realesrgan-x4plus-anime` | 超分 | CoreML + ncnn | 4        |
| `rife-v4.6`               | 补帧 | ncnn          | —        |

默认模型为 `realesrgan-x4plus`，在实拍皮肤上保留更多纹理；动漫模型则面向动画内容。

当网络原生倍数高于 4x 时，应用会按原生倍数推理，再用 Lanczos 缩放到目标尺寸。这样既保持画质，又不必为每个倍数维护独立网络。

自动引擎模式下，应用会优先选择能原生输出目标倍数的引擎。`realesr-animevideov3` 有原生 2x/3x 的 ncnn 权重，因此 2x/3x 会走 ncnn，而不是 CoreML 的固定 4x 再缩小；4x 时仍默认 CoreML，因为速度更快。

模型管理器也支持下载清单（`src-tauri/resources/models.json`）。把 `baseUrl` 指向发布服务器并补充各平台文件条目，即可启用按需下载；下载的模型包存放在用户数据目录，并优先于内置文件。`baseUrl` 为空时使用内置模型，下载按钮禁用。

## 项目结构

```text
src/                    前端（原生 HTML/CSS/JS，无构建步骤）
  index.html
  app.js
  i18n.js
  locales/{en-US,zh-CN}.json
tests/                  i18n 与语言键一致性的 Node 单元测试
src-tauri/
  src/                  Rust 后端：命令、流水线、模型注册表
  coreml/main.swift     CoreML 超分 sidecar
  binaries/             sidecar（已 gitignore，由脚本准备）
  resources/models/     内置模型
scripts/                sidecar 与 FFmpeg 构建脚本
.github/workflows/      ci.yml（检查）与 build.yml（打包）
```

## 性能说明

在 Apple Silicon 机器上使用 CoreML 引擎的实测数据：

- `realesr-animevideov3` 4x，256 px 分块：神经引擎上约 9.5 ms/块。
- `realesrgan-x4plus-anime` 4x，512 px 分块：约 200 ms/块。
- `realesrgan-x4plus` 4x，512 px 分块：神经引擎上约 680 ms/块（该网络用 `all` 或 GPU 更慢）。

在 3 秒 320x180 测试片段上，完整 CoreML 2x 流程处理 90 帧约 7.8 秒（含进程启动与模型加载）；ncnn 流程约 16.7 秒。CoreML 输出与 ncnn 高度一致（开发期间使用的测试图案 PSNR 高于 50 dB）。

流水线的设计目标是让推理引擎成为瓶颈，而不是抽帧、合成或界面。

## 已知限制

- Windows 构建由 CI 产出，尚未在开发环境的 Windows 真机上验证。
- CoreML 模型包仅限 macOS；Windows 上会隐藏仅支持 CoreML 的 `realesr-general-x4v3`。
- 当前版本未配置模型下载服务器，因此依赖内置模型。
- 未做代码签名与公证；macOS 首次启动可能需要右键 → 打开，Windows 可能需要「解除锁定」。

## 第三方软件

参见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 与 `src-tauri/resources/LICENSES/`。FFmpeg 以 `--enable-gpl --enable-version3` 构建，因此分发的二进制为 GPLv3；x264 为 GPL，vid.stab 为 LGPL。若再分发构建产物，请遵守相应许可证。
