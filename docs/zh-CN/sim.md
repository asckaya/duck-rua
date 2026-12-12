# sim — 鸭子的身体，没有鸭子

> [English](../../sim/README.md) · **中文**

`microduck_sim` 是一个 MuJoCo 身体服务器：它推进 MicroDuck 的物理，输出一个舵机总线会报出来的关节状态，
接收一个舵机总线会收到的目标值。`robotd --sim` 用 TCP 跟它说话，而不是跟十五个电机说话，所以总线以上的一切
——50 Hz 控制环、ONNX 策略、安全包络、摔倒检测、里程计、整个 IPC 面——都是真鸭子上跑的那份代码。

```
git submodule update --init          # 两个官方仓库，按 pin 检出
cargo xtask sim setup                # sim/.venv + 守护进程（vendor/microduck）
cargo xtask sim up                   # 身体 + robotd + tofd + mapd
cargo xtask sim e2e                  # 对着已启动的栈跑完整 tool 面
cargo xtask sim ctl robot do sit_toggle   # 官方 robotctl，指向这个栈
cargo run -p agentd -- observe
```

## 这里有什么，从哪来

| 文件 | 干什么 |
| --- | --- |
| `microduck_sim/body_server.py` | 身体：50 Hz 跑 `mj_step`，每只鸭子一个 TCP 口，`read`/`write`/`hello` |
| `microduck_sim/camera.py` | 头相机（UYVY 640×360，独占一个口）和**我们的第三视角 `View`** |
| `microduck_sim/tof.py` | 8×8 深度阵列当作高度场，画到渲染帧上 |
| `microduck_sim/__init__.py` | 来处，以及那一处新增 |

从 `pollen-robotics/microduck_rl` 的 `src/mjlab_microduck/sim/` 取来（子模块
`vendor/microduck_rl` 钉的就是这棵树，可以直接 diff 它）。**代码是 Apache-2.0**，按仓库 `LICENSE` 的条款
放在这里。机器人描述——网格、MJCF、执行器参数、上游 `.../src/mjlab_microduck/robot/` 里的 25 MB STL
——上游 `pyproject.toml` 标的是 **CC-BY-NC-SA-4.0**，所以*不*复制进来。两者都是 `vendor/` 下的子模块
——`vendor/microduck`（守护进程）与 `vendor/microduck_rl`（模型与训练树）——pin 是本仓库历史里的一行，
许可只对子模块里的文件生效。

```sh
export MICRODUCK_RL=$PWD/vendor/microduck_rl
```

或者用 `MICRODUCK_SCENES=<...>/src/mjlab_microduck/robot/microduck` 直接点名目录。这两个变量是加载器
自己的，用来手工起身体；`cargo xtask sim` 从 `sim/config.toml` 设置它们，自己不读任何环境变量。

## 唯一的新增：`View`

`View` 从外面渲染这个场景——一台离躯干一臂远的自由相机，跟着车体，480×270 RGB、10 fps、一个 TCP 口，
每帧 `struct.pack("<IHHB", len, w, h, 3) + rgb`。

为什么要它：头相机是给鸭子眼睛用的，对人来说那是一张错的画。只有一张图的面板只能给"鸭子看见什么"或者
"鸭子在干什么"，给不了两者，而"它在走还是里程计在骗人"这个问题的答案在外面那张图上。为什么是 RGB、为什么
头是 9 字节：唯一的消费者是浏览器面板，猜一种像素格式等于给第二个消费者留了个 bug；头相机保留它 4 字节的头，
因为那一条的两端都已经知道它是 UYVY 640×360。

## 端口

| 端口 | 谁 |
| --- | --- |
| 7801 | 身体的舵机状态口（`robotd --sim` 连这里） |
| 7901 | 头相机帧，UYVY（要开：`cargo xtask sim` 的 `--set camera=true`，或这里的 `--cameras a`） |
| 7902 | 第三视角帧，RGB（要开：`cargo xtask sim` 的 `--set media=true`，或这里的 `--view-port`） |
| 8080 | `mediad` 的网页控制台和 `/frame` PNG |

## Linux 与 macOS

两边都能跑。差别就是你会猜到的那些：

* **窗口。** `cargo xtask sim --set view=true up` 打开 MuJoCo 窗口。macOS 上窗口必须占主线程，`mjpython`
  就是干这个的；用普通 `python` 时 MuJoCo 抛一下、自己接住、然后无头跑——看起来和"窗口没开"一模一样。
  `cargo xtask sim` 发现有 `mjpython` 就用它。Linux 上普通解释器就够。
* **GStreamer。** 只有 `mediad` 需要，而且只为了面板里的头相机。macOS：`brew install gstreamer
  libnice-gstreamer`（两个 formula；Homebrew 的 `gstreamer` 不依赖 `libnice-gstreamer`，少了它 `webrtcbin`
  没有 ICE agent）。Debian/Ubuntu：`libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev`。
  第一次要扫约 270 个插件，几分钟；`mediad` 没事，它只是在数。
* **上游那两个构建 bug。** 在这个 pin 上 `configd` 在 Darwin 上编不过（`libc::CLOCK_BOOTTIME`），
  `robotctl` 在哪都编不过（构造 `SkillDef` 时没给 `phase_end`/`phase_period`）。两个都不在 agent 与机器人
  之间，所以 `cargo xtask sim setup` 只编 `robotd` 和 `mediad`，不碰它们。Linux 上，
  `daemon/microduck-feetech-src/scripts/duck-sim` 会全编，那个工具更全。
