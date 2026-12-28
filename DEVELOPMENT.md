# TransDesk 开发说明

## 当前状态

0.1.0 提供浏览器 Demo 和 Windows 桌面开发版。示例、设置和翻译交互在 `src/`，服务接入、快捷键、凭据与托盘在 `src-tauri/src/`。其中 `ocr/` 是本机识字，`capture.rs` 是截图选区，`providers/ollama.rs` 是 Ollama 自己的接口。正式标识为 `com.transdesk.desktop`，开发标识为 `com.transdesk.development`，设置和凭据按标识区分。

## 已定的

- 常驻托盘，快捷键唤起并带入剪贴板。支持左右、上下两种布局。
- 普通粘贴自动翻译和划选自动解释默认关闭。词条和整段可手动切换。
- 首版覆盖整段、词条和上下文解释。暂无历史记录、文档翻译、划词浮窗或账号同步。
- 截图识别只做 OCR，不用多模态模型看图。要做到能单独当图片转文字的工具用。
- Ollama 走它自己的接口，和三家云端并列。通用的 OpenAI 兼容接口保留。

## 模型定的默认

呼出直接翻译默认开启，超过 8,000 字需确认。自动方向一般将外文译成中文、中文译成英文。词条或整段先按规则判断，云端决策默认关闭。预填模型和各家可用参数以实际连接为准。

识字用 PP-OCRv6 small，由 [rten](https://github.com/robertknight/rten) 在 CPU 上跑，模型随仓库和安装包分发，约 30 MB。选它的依据是 32 张虚构截图上字符错误率 0.27%（不计空格）。另有 5 张中文图片，它全部认对，Windows 自带 OCR 错 6% 到 76%。更小的 tiny 认不了日文。ONNX Runtime 结果相当，但会让程序依赖 `MSVCP140.dll` 和 `DirectML.dll`，所以没用。检测后处理、裁切和排版在 `src-tauri/src/ocr/` 里自己实现。

截图识字的快捷键默认 `Ctrl+Alt+D`。识别完不自动复制，也不自动翻译。

Ollama 的上下文至少 8192，按原文长短加倍往上取，不超过模型上限。已经加载的够用就沿用，免得重新加载。装不下时报错，不截掉原文。

## 怎样验证

先用 `npm ci` 安装依赖。前端执行 `npm test` 和 `npm run build`。Windows 原生测试执行以下命令。

```powershell
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

Demo 用内置样例模拟，不含识字。桌面版已有本地 Ollama 的手动验证，涉及呼出、整段、词条、划选解释、停止和模型列表。连真实 Ollama 的测试这样跑，会用到显存。

```powershell
$env:TRANSDESK_LIVE_OLLAMA = "http://127.0.0.1:11434"
$env:TRANSDESK_LIVE_MODEL = "qwen3.5:9b"
cargo test --manifest-path src-tauri/Cargo.toml -- --ignored --nocapture --test-threads=1 live_
```

识字的单元测试直接用随仓库的模型读一张虚构截图。截图选区在单块 1920×1080、100% 缩放的屏幕上实测过，多屏和不同缩放还没有。三家云端服务及决策模型的真实成功请求仍待验证，接口单测和错误响应不能代替这一步。需要真实模型服务的测试默认忽略。

测试只使用虚构输入和专用配置，避免读取使用者的剪贴板。桌面交互、打包和安装分别确认。