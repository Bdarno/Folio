# Kindle Voyage 真机部署指南

本指南适用于已越狱并安装 **KUAL**（Kindle Unified Application Launcher）的 **Kindle Voyage**（第 7 代，`1072×1448`，300 ppi，i.MX6SL）。Folio 为静态链接 ARMv7 musl 单文件二进制，不改动任何系统分区。

## 1. 构建与打包

在开发机（macOS / Linux）根目录执行：

```sh
source "$HOME/.cargo/env"
make check
make package-kindle
```

打包产物位于 `dist/kindle/`：

- `dist/kindle/extensions/folio/`：标准 **KUAL 插件目录**（推荐）
  - `config.xml`、`menu.json`
  - `bin/folio_kual.sh`、`bin/folio`（ARMv7 静态 stripped 二进制）
  - `folio/{books,fonts,wallpapers,dicts,logs}/`
- `dist/kindle/Folio.sh` + `dist/kindle/folio/`：独立脚本启动方式（备选）

## 2. 安装到 Kindle Voyage

### 方式一：KUAL 插件（推荐）

1. 通过 USB 连接 Kindle Voyage。
2. 将 `dist/kindle/extensions/folio` 整个目录复制到 `/mnt/us/extensions/folio/`。
3. 弹出 USB，打开 **KUAL → Folio · 素笺**，即可看到五个入口：
   - **启动 Folio · 素笺**
   - **无线伴侣（传书与搜索）**
   - **硬件自检诊断**
   - **切换到安卓系统（微信读书 / VoyagerOS）**
   - **恢复 Kindle 原生界面**

### 方式二：Universal Hotfix（免 KUAL，直接从书库点击）

1. 将 `dist/kindle/folio` 复制到 `/mnt/us/folio/`，并将 `dist/kindle/Folio.sh` 复制到 `/mnt/us/documents/Folio.sh`。
2. 弹出 USB 后，直接在 Kindle 图书馆点击 **Folio** 即可启动（脚本会自动兼容 `/mnt/us/folio/` 与 `/mnt/us/extensions/folio/` 两种目录结构）。

> 首次试跑如果不想挂起原生系统 UI，可在 SSH 下用 `FOLIO_KEEP_GUI=1 sh /mnt/us/extensions/folio/bin/folio_kual.sh start` 安全验证。

## 3. 首次上机自检（`--probe`）

点击 KUAL 菜单中的 **硬件自检诊断**，结果会写入：

```text
/mnt/us/extensions/folio/folio/logs/probe.log
```

重点检查：

- **`[framebuffer]`**：分辨率应为 `1072x1448`，`bpp=8`，并确认 `inverted` 状态。
- **`[input]`**：确认是否识别到 `role=keypad`（`fsr_keypad` 压感翻页键）与 `role=touch-mt` / `touch-st` 触摸屏及其 `abs_range`。
- **`[sysfs]`**：确认电池、前光节点（`fl_tps6116x0/fl_intensity`）、压感键开关（`fsr_keypad*/event_enable`）与压电马达（`drv26xx_haptics0/{program_fade,gain_setting,ram_index,go}`）状态。
- **`[dual_boot]`**：检查 `/mnt/us/documents/VoyagerOS.sh`、`Readom.sh` 与共享壁纸目录 `/mnt/us/sleepwall` 是否存在。
- **`fonts_discovered`**：Folio 会自动扫描 `folio/fonts/`、`/mnt/us/fonts/` 及 Kindle 自带 `/usr/java/lib/fonts/`。

## 4. 触摸屏坐标轴校准（如遇点反）

在 **无线伴侣 → 设置 → 触控校准** 中选择交换横纵轴、左右翻转或上下翻转，点 **应用设置**。修改对下一次触摸生效。测试期间保持无线伴侣打开，方便从手机撤回改动。

也可以退出 Folio 后编辑 `/mnt/us/extensions/folio/folio/state.json` 中的 `touch_calibration` 对象，保留其余字段。默认值如下。

```json
{
  "touch_calibration": {
    "swap_xy": false,
    "flip_x": false,
    "flip_y": false
  }
}
```

保存后重启 Folio 即可生效。

## 5. 书架与无线伴侣

### 书架和续读

启动时自动恢复上次在 `folio/books/` 中阅读的书籍、章节和页码。找不到书籍或解析失败时打开内置样章。命令行指定的 `--book`、`--chapter`、`--page` 优先。

在书架顶部轻触 **排序**（单页书架时自动右对齐），依次切换最近阅读、书名和格式。轻触某一行的 **管理**，选择 **重置进度** 或 **删除书籍**，再点确认。删除会永久移除本地文件。两种操作都保留书摘，原书缺失时无法跳回原文。书架底部为触控 **5 键导航 Dock**：**无线传书 / 书摘书签 / 文件管理 / 休眠看板 / 安卓系统**。

### 手机操作

1. 在书架底栏点击 **无线传书**，或在阅读菜单「统计」页点击 **无线伴侣**，也可在 KUAL 中打开 **无线伴侣（传书与搜索）**。
2. 手机与 Kindle 连接同一可信 Wi-Fi，扫码或在浏览器中打开屏幕上显示的地址。服务使用局域网 HTTP，没有登录验证。同一网络上能访问该地址的设备都能查看书摘、改设置和删书。使用完请轻触 Kindle 页底关闭服务。
3. 手机上的四个页面分别提供以下操作。

| 页签 | 功能 |
| --- | --- |
| 文件 | 完整文件管理：分类浏览书籍、字体、壁纸、离线词典 `dicts/`（支持 `.ifo` / `.idx` / `.idx.gz` / `.dict` / `.dict.dz`）、共享 `sleepwall/`、只读原厂 `documents/` 与日志；支持上传（可勾选将壁纸直接存入共享 `sleepwall/`）、反向下载、重命名（自动迁移阅读进度、书摘与书签关联）与确认删除（原厂书库只读防误删）。 |
| 搜索 | 输入 1 至 64 个字符，在当前书中查找，最多显示前 30 个命中段落。点击结果后 Kindle 进入对应章节，优先定位到段落所在页，同时关闭无线连接。 |
| 书摘 | 查看完整摘录、删除、补充最多 500 字的批注。清空后保存即可移除批注。导出的 Markdown 同时包含批注与**折角书签**列表。 |
| 设置 | 调整预设、字号、行距、页边距、自动全刷、**局刷波形（REAGL / GL16 / DU）**、**翻页动画（折角微翻 / 纸页拂过 / 关闭）**、**点击翻页区域（标准左右 / 单手右持 / 上下翻页）**、**页脚信息（含全览状态栏）**、**左边缘滑动调光**、**扫描版 / 漫画自动裁白边**、**横屏阅读（按书独立记忆）**、**翻页点震反馈**、左手模式与触控校准。展开休眠显示设置壁纸（支持透明 PNG 叠加在当前阅读页上）、封面或日历看板。 |

支持的书籍为 `.epub`、`.pdf`、`.cbz`、`.fb2`、`.fb2.zip`、无 DRM 的 `.mobi`、`.azw3`、`.azw`、`.txt` 和 `.md`。PDF 支持文字重排（可调字号、搜索与选段摘录）、封面提取及常见 JPEG 扫描页按需加载，暂不支持加密 PDF 或复杂图形版面原样渲染。CBZ 漫画包支持自然数字序排页、全屏居中适配与按需加载。字体支持 `.ttf`、`.otf`、`.ttc`，壁纸支持 `.png`、`.jpg`、`.jpeg`。三类文件分别存放在 `folio/books/`、`folio/fonts/` 和 `folio/wallpapers/`。

桌面运行 `make window` 后按 `W` 即可测试跳转。独立的 `--serve` 没有阅读界面，只提供搜索预览，设置在下次打开阅读器时生效。可配合 `--book` 指定搜索的书籍。

## 6. 防系统抢屏与紧急恢复

- 启动脚本默认使用 **快速挂起模式**（暂停 `awesome` 窗口管理器、隐藏 `pillow` 状态栏、冻结 `volumd` 并由 Folio 通过 `EVIOCGRAB` 独占触控与压感键），退出时约 **1 秒**即可直接恢复原厂桌面，不会触发「树 + 进度条」重启画面；同时会自动调用 `lipc-set-prop com.lab126.powerd preventScreenSaver 1` 防止抢屏，并临时在 `wlan0` 放行 TCP `8088` 端口供无线伴侣使用。
- 若需退回旧版停止 `lab126_gui` 的模式，可在启动前设置 `FOLIO_STOP_FRAMEWORK=1`。
- 若遇到异常退出导致界面停滞，点击 KUAL 中的 **恢复 Kindle 原生界面**，或在 SSH 执行：
  ```sh
  killall folio; killall -CONT volumd awesome; lipc-set-prop com.lab126.pillow disableEnablePillow enable; lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home; lipc-set-prop com.lab126.powerd preventScreenSaver 0
  ```

## 7. 按键与手势速查

下表使用默认右手模式。开启左手模式后，左右压感键的短按与双击功能互换，屏幕翻页区域也按当前模式镜像。滑动方向保持不变。阅读菜单采用**顶栏快捷条 + 中间实时预览 + 底部 4 标签页（排版 / 显示 / 交互 / 统计）**布局；二级页面底部均提供可点击的 `[ ‹ 上页 ] [ 下页 › ] [ 返回 ]` 实体描边按钮。

| 操作 | Kindle Voyage 真机 | 桌面模拟器（`make window`） |
| --- | --- | --- |
| 下一页 / 上一页 | 右/左压感键短按、按点击区预设轻点（标准左右 / 单手右持 / 上下翻页）、左/右滑动 | `→`/`←`/`Space`/`J`/`K`、鼠标点击或拖拽 |
| 呼出 / 收起分栏菜单 | 压感键长按、点屏中央（或轻点打开菜单后的空白正文）、上/下滑 | `M` / `Esc` |
| 折角书签 | 轻点阅读页右上角，或菜单顶栏「折角书签」（激活态反白） | `B` |
| 左边缘滑动调前光 | 竖屏下屏幕左边缘（约 12.5% 宽）上下滑 `±10%` 并弹出 HUD 提示（横屏自动防误触回退翻页） | 左边缘鼠标上下拖拽 / `L`, `,`, `.` |
| 一键全刷清残影 | 菜单顶栏「全刷清残影」 | `R` |
| 选段摘录 / 查词 | 菜单顶栏「摘录 / 查词」（或左压感键双击）→ 底栏「保存整段」/「查词」（词典放 `folio/dicts/`，支持 `.idx` / `.idx.gz` / `.dict.dz`） | `V`（查词），方向键 / `Enter`，`Esc` 取消 |
| 书摘与书签 | 首页底栏「书摘书签」或菜单顶栏 / 统计页（双标签页切换） | `N`（`D` 删除） |
| 屏上 5 栏文件管理 | 首页底栏「文件管理」（`书籍 / 字体 / 壁纸 / 词典 / 日志`） | `E` |
| 切换页脚 5 档信息 | 轻点页脚区域（章页进度 / 全书进度 / 剩余时间 / 电量页码 / 全览状态栏含本地时钟） | `G` |
| 进度条跳转 / 上下章 | 菜单底栏顶部 `‹ 上章` / 可点击进度条 / `下章 ›`（保持菜单打开实时预览） | `T` → 数字键 |
| 返回跳前位置 | 菜单顶栏「↩ 跳回」（存在跳转历史时显示） | `U` |
| 数字键盘跳章 | 目录顶部 `[ 跳章 ]` 按钮 | `T` → 数字键 |
| 排版与自动裁白边 | 菜单「排版」栏：字号 / 预设 / 行距 / 边距 / 字体 / 墨色 / **裁白边开关**（扫描 PDF & CBZ） | `P`（预设），`9`/`0`（字号） |
| 横屏 / 竖屏阅读 | 菜单「显示」栏切换（每本书独立记忆，或无线伴侣） | `Y` |
| 反色阅读 / 波形 / 翻页动画 | 右压感键双击，或菜单「显示」栏（`REAGL / GL16 / DU`、**折角微翻 / 纸页拂过 / 关闭**；连翻自动跳过动画防卡顿） | `I` |
| 休眠与自动熄灯 | 短按电源键 / 合上磁吸保护套 / 菜单「交互」栏「立即进入休眠看板」（唤醒自动恢复前光） | `S` / `C`（切换模式） |
| 排序 / 重置 / 删除书籍 | 书架「排序」 / 书籍右侧「管理」 | `O` / `R`（书架管理弹窗）/ `D`，`Enter` 确认 |
| 无线伴侣 | 首页底栏「无线传书」或菜单「统计」页「无线伴侣」 | `W` |

## 8. 双系统共存与微信读书整合（Folio × VoyagerOS / Readom）

Folio 专注极致轻快省电的本地阅读；微信读书、Legado、浏览器等安卓 App 可交给 **VoyagerOS / Readom**（零写分区双系统）。两者在 `/mnt/us/` 下完全互不冲突、并共享书库与壁纸：

```text
/mnt/us/
├── extensions/folio/      # Folio KUAL 插件与二进制
├── folio/                 # 可选统一数据目录（books / fonts / wallpapers / dicts / logs / state.json）
├── documents/
│   ├── Folio.sh           # Universal Hotfix 书库入口（免 KUAL）
│   ├── VoyagerOS.sh       # 安卓双系统入口（或 Readom.sh）
│   └── *.epub / *.pdf ... # 原厂书库（Folio 自动只读扫描，禁止误删）
├── sleepwall/             # 共享休眠壁纸目录（透明 PNG 直接叠加在末帧书页上）
└── android/               # VoyagerOS / Readom 数据（system.img / data.img）
```

### 跨系统协同工作流
- **书籍互通**：在 Folio 中打开即自动只读扫描 `/mnt/us/documents/` 里的受支持格式（跳过 `.sh`、`.zst` 等非书籍文件）；在 Android（VoyagerOS）内可通过「内部存储 → `kindle/folio/books/`」直接读写 Folio 书库，下载好的书重启回原厂打开 Folio 即刻出现。
- **壁纸共用**：将带透明通道的 PNG 放入 `/mnt/us/sleepwall/`，Folio 与 VoyagerOS 会共用同一份休眠壁纸。Folio 在休眠时会把不透明区域绘制在最后一帧阅读页上，透明区域保留清晰的书页文字。
- **书摘互通**：Folio 导出的 Markdown 书摘保存在 `folio/` 下，在 Android 侧同样可以通过 `kindle/folio/` 打开或备份。
- **一键切换**：除了在原厂 KUAL 点击 **切换到安卓系统（微信读书 / VoyagerOS）**，也可以直接在 Folio **首页底栏「安卓系统」** 或 **阅读菜单「统计」页「切换安卓」** 二次确认后直接交接启动 `VoyagerOS.sh`（跳过恢复原厂桌面，省去等待）；阅读本地书时长按电源键重启回原厂即可秒开 Folio。

### 真机硬件保护说明（吸收自 Readom #27 / #45 实测）
- **压感翻页键（`fsr_keypad`）**：启动时自动检查并临时开启 `event_enable`，退出时恢复原值；键码同时兼容 `KEY_PAGEUP/PAGEDOWN` 与 `KEY_VOLUMEUP/VOLUMEDOWN`（115/114）。
- **压电点震（TI DRV2667）**：仅在检测到波形 RAM 未编程（`ram_index == 0`）或设置 `FOLIO_FORCE_HAPTIC_INIT=1` 时写入经校验的 `1|1|1|18|c8|3|0|`（`repeat_count=1` 防无限震动，末尾保留 `|` 防驱动越界）；可在无线伴侣设置中随时关闭。
- **EPDC 防碰撞与波形选择**：每次刷新前等待上一帧 marker 完成避免快速连翻残影堆积；可在阅读菜单「显示」栏或无线伴侣中切换 `REAGL` / `GL16` / `DU` 局刷波形。

### VoyagerOS 流畅度与省电调优清单（针对单核 1 GHz / 512 MB RAM）
1. **预设与 EPDC 热调优**：默认用 `fast` 预设；若主要精读文字，可通过 ADB 动态调整 `debug.pw3.epdc.settle_ms`（如 `250`）与 `full_every`（如 `12`–`15`），减少高功耗全刷次数（每 16 帧自动重新读取）。
2. **ADB 零风险减负**：关闭过渡动画（`window_animation_scale` / `transition_animation_scale` / `animator_duration_scale` 设为 `0`）；限制后台进程数为 `1`–`2`；对微信读书墨水屏版、Legado 等常用 App 执行 `cmd package bg-dexopt-job` 或 `cmd package compile -m speed-profile -f <pkg>`，显著降低冷启动与翻页 GC 卡顿；精简停用不用的后台包与自启同步。
3. **微信读书 & 省电习惯**：关闭翻页动画、背景音频与推荐流；平时阅读开飞行模式（`ath6kl_sdio` 持续保持 Wi-Fi 关联是待机掉电大户）；纯本地书直接切回原生系统用 **Folio**，可获得数倍续航与更低内存占用。
4. **进阶镜像级优化（可选 Fork `VoyagerOS` 自编译）**：在 `init.kv.peripherals.rc` 中核查 `swappiness` 与 `ondemand` 采样率（源码注记 `sampling_rate=25000` 较激进，纯阅读可适当放宽至 `50000`–`80000` 省电，`up_threshold` 因 Lab126 触控覆盖机制无法持久维持 60）；评估启用 `ro.config.low_ram=true` 与轻量 zram（视内核 `CONFIG_ZRAM` 支持情况），并用 `dumpsys batterystats` / `wakelocks` 排查异常唤醒。
