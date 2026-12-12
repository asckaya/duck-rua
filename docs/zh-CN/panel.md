# 面板

> [English](../panel.md) · **中文**

`serve --web` 起的那一页，和 MCP、`think` 调用同一套 tool。前端在 `web/`（React + TypeScript +
Vite），构建成单个 html（300 kB / 94 kB gzip），`include_str!` 进二进制。

```
cargo build --features web,fake
./target/debug/fake-robotd /tmp/duck.sock &
./target/debug/agentd --socket /tmp/duck.sock serve --web     # http://<this machine>:8770
```

和 `/mcp` 共用端口：`serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770`。

## 布局

- 左栏：两块画面（鸭子眼里的头相机 + 仿真器的第三人称视角），下方读数条、头部深度网格、里程计小地图、
  WASD 驾驶、`STOP`、从 `robot.policies` 读出来的 skill 按钮、音效按钮。小地图把 `mapd` 建的地图
  以占据格画在轨迹下面：只画墙，用同一瞬间的 map→odom 变换放置，所以鸭子走动时墙不动。
- 右栏：对话。每条 tool call 一行，返回的图片以缩略图挂在同一行；底部输入框 + 麦克风。
  有内容时头部出现 `新对话`：清空这一页，同时让模型忘掉刚才的全部对话（`POST /api/chat/new`），
  之后只带着开场简报回答。
- 右上：模型 / 电压 / policy / gate 四个读数，齿轮打开设置抽屉（LLM base、model、key，相机地址，
  配置路径，`测试连接`）。

两块画面按各自宽高比分缝（竖的头相机 + 16:9 的仿真视 → 缝隙在 0.24），
拖过分隔条后按手动比例固定。没有仿真视角时只画一块。

## 画面

头相机每帧是 `mediad` 的一次完整快照（Mac 上约 90 ms），两条流都走
`multipart/x-mixed-replace`：`/api/frame.mjpg`、`/api/view.mjpg`。同一个 `<img>`、同一个解码器，
帧到达即替换。实测头相机 8.7 fps、仿真视 10 fps（`VIEW_FPS = 10`）。

`FRAME_GAP = 110 ms`、`VIEW_GAP = 100 ms`；流断开时前端回退到逐张取，服务端在暂时取不到帧时
重发上一帧。

**头相机是竖的**：Zero 3W 的 IMX219 转了 90° 安装，传感器 640×360 的横向画面在房间里就是竖的。
`mediad` 只在 `MediaFrameHeader.rotate` 里报角度，`snapshot::png` 按挂载角转一次；MuJoCo 相机
按同一挂载角 roll，仿真画面同样是竖的。

## 头部深度

`tofd` 是独立守护进程、独立 socket（`/run/tofd/tof.sock`，仿真里是 `$STATE/tofd.sock`），
`robotd` 从来看不到一帧。`agentd` 因此开第二条连接，把最后一帧留在内存里；`/api/tof` 5 Hz 给页面，
`observe` 每次读同一帧。

页面画的是 **8×8 原始 zone**：行 0 在上、列 0 在传感器左侧，近处偏锈红、远处偏青，空格是
「这个方向什么都没测到」（传感器的 `255`），斜纹格是「测了但失败」（带 ST 的状态码）。三种状态
三种画法，不共用色带。

网格按行列画，不画透视。

**方向另算，且只在需要方向的地方算。** `crates/agentd-core/src/depth.rs` 用 `robot.model` 的
`tof_beams`（64 条射线的传感器系方向）、`RobotState::frames.tof` 的位姿和 `safety.gravity`（躯干
系的重力投影）把每一格推成躯干系的方向，只留 ±25° 前向锥、仰角 −30°..+20° 的射线，再按躯干离地
高度把「地面」剔掉；剩下的最小值就是 `observe` 的 `front_m`，页面读数条
叫「正前方」。守卫在 `front_m < 0.25 m` 时拒绝向前（`Stop::Blocked`）；没有传感器或没有 `robot.model`
时这个事实是 `None`，规则不触发，**不会把「没测」当成「通畅」**。

## 身体读数

深度网格右边那列是 `observe` 里剩下的身体事实，一行一个来源：`attitude`（IMU 的俯仰/横滚/偏航
角速度，`safety.gravity` 不在时用四元数算）、`loop_health`（`robot.health.control_loop` 的
目标/实际频率与超时次数）、`head`（`RobotState::head` 四个关节，名字来自 `robot.model` 的
`head_joints`）、`motors`（最热的舵机）、`hearing`（`RobotState::hearing` 的抚摸/声音/人声）、
`impacts`（`impact_guard` 里非零的关节）、`pad`（`pad.bindings`：每个键跑哪个技能，`关` 是被
人故意关掉的键，`✗` 是这个鸭子没有那个技能）、`life`（`robot.vetbook` 的开机次数、摔倒次数、
累计里程）。`null` 的那一行不画。

头朝下看，最近的一格通常就是面前的地板（仿真里稳定 0.38–0.45 m）；原始最小值不当作
「前方障碍」，`observe` 的 `front_m` 是剔掉地面之后的值。

## 语音

浏览器侧：`SpeechRecognition` 做识别，`speechSynthesis` 做朗读；录音前用 `AnalyserNode` 量电平
（`QUIET_RMS = 0.008`、`MIN_SECONDS = 0.35`），太安静就不发请求。配置了服务端 ASR/TTS 时改走
`POST /api/voice`（原始录音字节 + `Content-Type`），SSE 依次回 `heard`、`tool`、`result`、
`reply`、`audio`、`done`；`POST /api/speak` 单独试嘴。接线见 [`voice.md`](voice.md)。

### 仿真里的耳朵和嘴

仿真机没有 3.5 mm 插孔，也没有 `arecord`：房间在浏览器那一侧。三个转发接口把页面变成
仿真机的声卡，两边都是裸 PCM，谁也不需要知道对方是 Rust 还是 JavaScript。

| 接口 | 方法 | 方向 |
|---|---|---|
| `/api/mic.ws?rate=16000&session=<id>` | GET | 页面上传 100 ms 一块的房间声音：一条 WebSocket 顶住整场会话；另一个标签页拿着麦克风时，最后一条文本消息就是原因 |
| `/api/mic` | GET | `listen` 订阅房间声音：SSE，每块 `{"kind":"pcm","rate":16000,"pcm":"<base64>"}` |
| `/api/play?rate=&channels=` | POST | `[tts] play` 推送要说的 PCM；任何在听播放流的页面都出声 |
| `/api/play` | GET | 页面订阅要播的音频：SSE，每块 `{"kind":"audio","rate":R,"channels":C,"pcm":"<base64>"}` |
| `/api/heard` | POST | `listen` 上报它听见了什么（`word`、`segment`、`say`、`reply`、`spoke`、`failure`） |
| `/api/heard` | GET | 页面订阅同一批事件，逐条原样转发 |

麦克风租约是「谁在说」，不是「谁连上了」：每块续租两秒，换一个 session 且租约还活着就是拒绝。
同一标签页的分块不会互相挤掉。

页面在播放时关掉上行：没有回声消除，麦克风听见的喇叭声就是噪音。这条半双工规则让
「鸭子说话」和「人说话」轮流进行，打断靠唤醒词（`barge_in`），不靠声学。

上传走 socket 而不是「每块一个 POST」：浏览器对同一个源只开六条连接，面板的两条画面、转发
和轮询已经占满，块排队就会迟到，队伍按设计丢最旧的块——听上去是词被剪接，而不是卡顿。

仿真机的配置因此只有两行：`[wake] panel = "http://127.0.0.1:8770"` 让它从浏览器取声音，
`[tts] play` 用 `curl` 把合成好的 PCM 推回页面。

## 接口

| 路径 | 方法 | 用途 |
|---|---|---|
| `/` | GET | 页面 |
| `/api/status` | GET | 版本、模型、ASR/TTS、相机、视角、tool 名 |
| `/api/state` | GET | `observe` 的结果 |
| `/api/tof` | GET | 头部深度：`connected`、`sensor`、`hz`、`cells`（每格 `{m}` / `{none}` / `{failed}`）、`nearest` |
| `/api/skills` | GET | `robot.policies` 的 skill 名 |
| `/api/sounds` | GET | 三个音效按钮 |
| `/api/frame`、`/api/frame.mjpg` | GET | 头相机 |
| `/api/view`、`/api/view.mjpg` | GET | 仿真第三人称视角 |
| `/api/config` | GET/POST | 读写配置（key 只回 `key_set`） |
| `/api/test` | POST | 用表单里的值试一次模型连接 |
| `/api/chat` | POST | 对话，SSE |
| `/api/chat/new` | POST | 忘掉这段对话，保留开场简报 |
| `/api/tool` | POST | 直接调一个 tool |
| `/api/voice`、`/api/speak` | POST | 语音 |
| `/api/mic` | GET/POST | 浏览器的麦克风：订阅房间声音 / 上传一块 100 ms |
| `/api/play` | GET/POST | 浏览器的喇叭：订阅要播的 PCM / 推一段要播的 PCM |
| `/api/heard` | GET/POST | `listen` 听见了什么：订阅 / 上报 |
| `/api/teleop` | POST | WASD 的 twist，8 Hz；**非零** twist 才取消所有 job（人手优先），零 twist 是松手不是抢车；deadman 兜底 |
| `/mcp` | POST | MCP streamable HTTP（`--http` 时挂载） |
| `/api/openapi.json` | GET | 整套 HTTP 面的 OpenAPI 3.1 文档；`x-tools` 里是同一份 tool 目录 |
| `/api/docs` | GET | 读这份文档的离线页面（无 CDN、无构建步骤） |

改了前端要重新 `bun run build` 并提交 `crates/agentd-panel/assets/index.html`；CI 会重跑构建并比对。
