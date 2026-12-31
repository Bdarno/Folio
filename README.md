# Folio · 素笺

[English](README_EN.md) · **简体中文**

**让尘封的 Kindle Voyage，回归一页好纸的质感与手感。**

*A lightweight pure-Rust native e-ink reading environment for Kindle Voyage (7th gen, 300 ppi).*

[![Device](https://img.shields.io/badge/device-Kindle%20Voyage%20(7th%20gen)-111111)](https://bdarno.github.io/Folio/)
[![Core](https://img.shields.io/badge/core-Pure%20Rust%20%C2%B7%20Zero%20C%20Deps-orange)](Cargo.toml)
[![Binary](https://img.shields.io/badge/ARMv7%20static-2.4%20MB-2b2b2b)](Makefile)
[![License](https://img.shields.io/badge/license-Apache--2.0%20%2F%20MIT-blue)](LICENSE-MIT)
[![Site](https://img.shields.io/badge/website-bdarno.github.io%2FFolio-000000)](https://bdarno.github.io/Folio/)

> **[访问项目官网与交互式预览 →](https://bdarno.github.io/Folio/)**  
> 已在 **Kindle Voyage（固件 `5.13.6`）** 真机实测验证：不改动原厂系统分区，**2.0 MB** 静态单文件启动，约 **18–40 MB** 内存占用，退出约 **1 秒**无缝回到原厂桌面；按需还可一键直切 **VoyagerOS（Android 8.1）** 运行微信读书。

---

## 界面预览

| 纸书阅读 · 中西文混排 | 书架首页 · 5 键底栏 | 快捷菜单 · 动画开关 |
| :---: | :---: | :---: |
| <img src="docs/assets/img/screen_reader.png" width="240" alt="Reader preview" /> | <img src="docs/assets/img/screen_home.png" width="240" alt="Bookshelf preview" /> | <img src="docs/assets/img/screen_menu.png" width="240" alt="Menu preview" /> |

| 可视化中文选字器 | 无线伴侣 · 扫码传书 | 全屏不透明水墨壁纸 |
| :---: | :---: | :---: |
| <img src="docs/assets/img/screen_fonts.png" width="240" alt="Font picker preview" /> | <img src="docs/assets/img/screen_transfer.png" width="240" alt="Wireless companion preview" /> | <img src="docs/assets/img/screen_wallpaper.png" width="240" alt="Sleep wallpaper preview" /> |

---

## 核心特性

### 1. 纯 Rust 零 C 驱动 · 极致轻快
- **单一静态二进制**：交叉编译至 `armv7-unknown-linux-musleabihf`（`2.0 MB`，stripped，零 C 运行时依赖）。
- **直连墨水屏**：操作 `/dev/fb0` 与 `mxcfb` ioctl，提供无黑闪 GC16 局部刷新、可调 `REAGL / GL16 / DU` 波形与自动全刷清残影周期。
- **压敏键与点震**：原生适配 Kindle Voyage `fsr_keypad`（支持 `event_enable` 自动保护与短/长/双击）、TI DRV2667 压电马达安全短震、左边缘滑动调前光、翻盖磁吸（`SW_LID`）自动休眠熄灯。
- **1 秒无缝退原厂**：借鉴 KOReader 快速挂起策略（暂停 `awesome`、隐藏 `pillow`、冻结 `volumd` + `EVIOCGRAB` 独占触控/按键），退出无需重启 `lab126_gui`，不再出现「树 + 进度条」等待画面（仍保留 `FOLIO_STOP_FRAMEWORK=1` 兼容回退）。

### 2. 纸书级中文排版 · 低内存按需光栅化
- **超低内存引擎**：使用 `ttf-parser` + `ab_glyph_rasterizer` 按需光栅化（实测 RSS 仅 **18–40 MB**，彻底消除旧版字体引擎 OOM）。
- **排版细节**：标点挤压与避头尾、中西文光学间距、行首前引号微调、三套一键预设（纸书经典 / 清爽通读 / 大字护眼）、行距/边距/字号/墨色加墨微调、折角书签与 90° 横屏阅读（按书记忆）。
- **可视化选字与自动补字**：支持中文友好字体名展示与风格提示；遇到韩文或特殊装饰符（如 `❀` `U+2740`）时通过懒加载回退链自动调用兄弟本地字体（优先文楷）与 Kindle 系统字库。
- **流畅翻页交互**：支持折角微翻 / 纸页拂过 / 关闭三档省电翻页动画；目录、选字器、书摘书签、文件管理与多页书架均支持上下/左右滑动整页翻页。

### 3. 无线伴侣 · 离线词典 · 双向文件管理
- **零配置局域网伴侣**：启动脚本自动在 `wlan0` 临时放行 TCP `8088` 端口（退出自动撤销），界面实时显示 Wi-Fi 连接状态、SSID 并提供开关/刷新按钮。
- **手机扫码即用**：无需安装 App，浏览器扫码即可上传书籍/字体/壁纸/词典、搜索当前书、批注书摘、导出 Markdown 与校准触控坐标轴。
- **离线 StarDict 词典**：纯 Rust 实现 `.ifo / .idx / .idx.gz / .dict / .dict.dz`（RFC 1952 `Z_FULL_FLUSH` 随机分块解压），选段即可本地查词。
- **屏上 5 栏文件管理**：直接在 Kindle 浏览和管理书籍、字体、壁纸、词典与日志（只读保护原厂 `documents/` 目录）。
- **完整系统控制与中英双语 UI**：内置 `Wi-Fi` 网络管理（扫描/连接/忘记/带大小写与符号密码键盘）、一键飞行省电模式（Eco，快照并在关闭时恢复原设置）、压感防误触锁定与三档灵敏度、DRV2667 三档震动强度、实时时区校准（`UTC-12..UTC+14`）、缓存清理与两步确认安全重启，并支持全界面 **简体中文 / English** 实时切换。

### 4. 休眠美学 & 双系统无痛共存
- **全屏不透明壁纸**：仓库内置 3 张 `1072×1448` 纯灰阶水墨壁纸（`folio/wallpapers/`），同时支持透明 PNG 末帧叠加、书籍封面与每日书摘日历看板。
- **与 VoyagerOS / Readom 共存**：所有数据位于 `/mnt/us/`，不改动任何系统分区；可从书架底栏或菜单一键交接启动 `/mnt/us/documents/VoyagerOS.sh`（Android 8.1 微信读书）。

---

## 支持格式

| 类别 | 支持格式 | 说明 |
| --- | --- | --- |
| 电子书 | `.epub`、`.pdf`、`.cbz`、`.fb2`、`.fb2.zip`、`.mobi`、`.azw3`、`.azw`、`.txt`、`.md` | 自动魔数探测；PDF 支持文字重排与扫描 JPEG 懒加载；CBZ 按自然序排页并支持自动裁白边；TXT 支持 UTF-8/UTF-16/GB18030 智能解码与章节切分；暂不支持 DRM 与加密 PDF |
| 字体 | `.ttf`、`.otf`、`.ttc` | 放入 `folio/fonts/` 或通过无线伴侣上传；`fallback/` 子目录专用于补字回退 |
| 壁纸 | `.png`、`.jpg`、`.jpeg` | 不透明图全屏显示，透明 PNG 自动叠加于当前阅读页 |
| 离线词典 | `.ifo`、`.idx`、`.idx.gz`、`.dict`、`.dict.dz` | 标准 StarDict 格式，放入 `folio/dicts/` |

> **说明**：开源仓库不打包第三方字体文件、版权书籍或大型词典库。推荐自行下载开源字体（如 [霞鹜新致宋](https://github.com/lxgw/LxgwNeoZhiSong)、[霞鹜新晰黑](https://github.com/lxgw/LxgwNeoXiHei)、[霞鹜文楷](https://github.com/lxgw/LxgwWenKai)）放入 `folio/fonts/`。

---

## 快速开始

### 在 Kindle Voyage 上安装

1. 确保 Kindle Voyage 已越狱并支持运行 `.sh`（如 Universal Hotfix）或已安装 **KUAL**。
2. 构建打包（见下方）得到 `dist/kindle/`：
   - **书库直启（推荐）**：将 `dist/kindle/Folio.sh` 拷入 `/mnt/us/documents/`，将 `dist/kindle/folio/` 拷入 `/mnt/us/folio/`。
   - **KUAL 插件**：将 `dist/kindle/extensions/folio/` 拷入 `/mnt/us/extensions/folio/`。
3. 安全弹出拔线后，在书库点击 **「Folio · 素笺」** 或打开 **KUAL → Folio · 素笺**。

> 完整部署步骤、硬件自检（`--probe`）、触控校准、快捷键速查与 VoyagerOS 调优指南，请参阅 **[docs/DEPLOY_VOYAGE.md](docs/DEPLOY_VOYAGE.md)**。

### 本地开发与交叉编译

```sh
# 1. 运行格式检查、三端 clippy（-D warnings）与全部单元测试
make check

# 2. 启动桌面交互模拟器（键盘/鼠标模拟压感键与触控）
make window

# 3. 无头渲染单页预览 PNG
make sim

# 4. 交叉编译并打包 Kindle Voyage ARMv7 静态发布包
rustup target add armv7-unknown-linux-musleabihf
cargo install cargo-zigbuild
make package-kindle
```

---

## 项目结构

```text
.
├── src/
│   ├── main.rs            # CLI 入口（sim / window / kindle / --probe / --serve）
│   ├── app.rs             # 状态机、手势与按键分发、页间动画与双系统交接
│   ├── ui.rs              # 墨水屏界面渲染（书架/菜单/目录/选字器/无线伴侣/文件管理）
│   ├── layout.rs          # 中西文混排、标点挤压、避头尾、富文本排版引擎
│   ├── font.rs            # ttf-parser 按需光栅化、中文名映射与懒加载回退链
│   ├── canvas.rs          # 16 级灰阶画布、Atkinson 抖动、旋转、裁白边与翻页动画
│   ├── book.rs            # 统一书目抽象、格式魔数探测与 EPUB/CBZ 解析
│   ├── pdf/               # 纯 Rust PDF 文字重排与扫描页解析（hayro-syntax）
│   ├── mobi/              # 纯 Rust MOBI/AZW3/KF8 与 HUFF/CDIC 解码
│   ├── fb2.rs / txt.rs    # FB2 与智能编码/分章 TXT 解析
│   ├── dict.rs            # 纯 Rust StarDict 离线词典引擎
│   ├── screensaver.rs     # 壁纸合成、书籍封面与每日书摘日历看板
│   ├── storage.rs         # 进度、书摘、书签、统计与本地时钟持久化
│   ├── transfer/          # 单线程 HTTP 无线伴侣、文件管理与手机端网页
│   └── hal/               # Kindle (/dev/fb0, mxcfb, evdev, EVIOCGRAB)、桌面窗口与模拟器后端
├── scripts/
│   ├── Folio.sh           # Universal Hotfix 书库直启脚本（快速挂起 + 自动放行 8088）
│   └── kual/              # KUAL 插件配置与启动脚本
├── folio/wallpapers/      # 内置 3 张 1072×1448 全屏不透明纯灰阶水墨壁纸
├── samples/               # 测试用无版权 TXT 样例
├── docs/                  # GitHub Pages 宣传页与 Kindle Voyage 部署指南
└── .github/workflows/     # CI 自动检查与 GitHub Pages 自动部署
```

---

## 致谢与许可

- 双系统共存与硬件保护思路致谢社区项目 [Readom](https://github.com/hbyxabc/readom) 与 [VoyagerOS](https://github.com/ShawnZhou1993/VoyagerOS)。
- 快速挂起/恢复桌面机制参考 [KOReader](https://github.com/koreader/koreader) 的 Kindle 启动脚本实践。
- 墨水屏刷新底层思路参考开源社区（如 FBInk）公开实现。
- 截图预览使用 [霞鹜新致宋](https://github.com/lxgw/LxgwNeoZhiSong) 与 [霞鹜新晰黑](https://github.com/lxgw/LxgwNeoXiHei)（OFL 1.1）渲染。

本项目采用 **[Apache-2.0](LICENSE-APACHE) OR [MIT](LICENSE-MIT)** 双许可开源。  
独立社区项目，与 Amazon、腾讯均无关联；越狱与双系统存在一定风险，操作前请备份重要数据。
