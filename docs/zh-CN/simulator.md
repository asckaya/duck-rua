# Simulator

> [English](../simulator.md) · **中文**

同一份 agentd 代码，`--socket` 指向仿真就对着仿真跑。仿真侧是 `robotd --sim` + MuJoCo 里的
鸭子身体：真物理、真 policy。

```sh
git submodule update --init  # 一次：两个官方仓库，按 pin 检出
cargo xtask sim setup        # 一次：sim/.venv（uv sync）、编译各 daemon
cargo xtask sim up           # body + robotd --sim + tofd + mapd（+ 相机 / 窗口）
cargo xtask sim status
cargo xtask sim e2e          # 对着已启动的栈跑完整 tool 面
cargo xtask sim ctl robot do sit_toggle   # 官方 robotctl，指向这个栈
cargo xtask sim down

./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock \
    --tof ~/.cache/agentd-sim/tofd.sock observe
./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock \
    --tof ~/.cache/agentd-sim/tofd.sock walk --vx 0.15 --seconds 4
```

`walk` 报的是位移测量值，不是命令值。

## 配置

`sim/config.toml` 是这个栈的唯一参数文件：路径、端口、场景、相机、写进 robotd 的那几项全在里面，
一份文件就能看出一个 stack 由什么组成。

```toml
daemons = "vendor/microduck"
rl = "vendor/microduck_rl"
state = "~/.cache/agentd-sim"
mode = "sim"                # 或 "fidelity"
scene = "cluttered"         # sim/scenes/<名字>.xml；"empty" 是上游空地板
view = false
camera = false
media = false

[ports]
body = 7801
frame = 7901
view = 7902
media = 8080

[fidelity]
latency_ms = 45
scale = 0.94
```

`cargo xtask sim config` 打印这个 shell 真正解析出来的值。三个入口，没有第四个：

```sh
cargo xtask sim up                                   # 这份文件
cargo xtask sim --set media=true --set camera=true up # 改一个键，为这一次
cargo xtask sim -c /tmp/other.toml up                 # 换一份文件
```

**不读任何环境变量。** 一个栈只由这份文件加上命令行给的 `--set` / `-c` 决定，两者走同一个
`assign`。未知键、非法布尔值、非法模式、缺键都是错误。读取用 awk，不依赖 `tomllib`：脚本在
`sim/.venv` 存在之前就要跑。

`cargo xtask sim get mode|ports.view|state|...` 吐单个值，给别的脚本（`cargo xtask try`）用；
`cargo xtask sim env` 吐 agent 需要的两个导出。

## 三级

| 级 | 组成 | 能证明 |
|---|---|---|
| L1 | `agentd-test-support` 的假 robotd：真协议、真 framing、真 deadman、可配死区 | 接线、帧率、guard 顺序、收敛 |
| L2 | `robotd --sim` + MuJoCo、`mediad --sim-camera`、`tofd --sim` | 真物理、真 policy、摔倒与起身 |
| L3 | 真鸭 | 真舵机、真电池、真网络 |

L1 的假 daemon 与生产共用同一个 `Duck`；`FakeOptions::gait_floor` 可以模拟步态死区。

## 两种模式

`mode = "sim"`（默认）与 `mode = "fidelity"`。两者的 `robot.state` 是同一套字段、同一条通道，
区别在数值质量：`fidelity` 在 `robotd` 与客户端之间插一个 `sim/fidelity.py` 代理，把里程计按
0.94 缩放、按走过的距离漂航向（0.012 rad/m）、加 45 ms ± 40% 抖动、每 N 帧丢一帧，并让电压随
负载下垂。模型看到的仍是 `pose`、`volts`、`frame_age_ms`，只是它们开始像真的。

```sh
cargo xtask sim --set mode=fidelity --set camera=true --set media=true up
cargo xtask sim --set fidelity.scale=0.9 --set fidelity.latency_ms=60 up
python3 -m unittest discover -s sim -p 'test_*.py'   # 代理自身的 8 个测试
```

`cargo xtask try` 自己不猜 socket：它调 `cargo xtask sim env` 取 `SOCK` 与 `TOF`。

相机降质在设置里（`[camera] degrade = true`：模糊、噪点、更重的 JPEG），逼近板载相机的成像。
`cargo xtask try` 写的就是这份设置。

## 场景

默认加载 `sim/scenes/cluttered.xml`：在上游 `scene.xml` 之上加一个篮球（可推动）、一张矮桌、
一个木箱和一个交通锥。

`scene = "empty"` 回到上游的空场景；网格是 CC-BY-NC-SA，在子模块 `vendor/microduck_rl` 里，
`meshdir` 在启动时替换成 `scenes =`（留空则由 `rl =` 推出）指向的目录。换场景不是换文件：`sim/scenes/` 里再加一份 xml，
`sim/config.toml` 里把 `scene` 改成它的名字即可。


```
cargo xtask demo                    # L1
cargo xtask sim up && cargo xtask try # L2 + 面板
```

## 量死区

步态区间见 [`contracts.md`](contracts.md)。复核方法：

```sh
cargo xtask sim up
./target/debug/agentd --socket ~/.cache/agentd-sim/duck.sock walk --vx 0.15 --seconds 4
python3 -c 'import socket,json;s=socket.create_connection(("127.0.0.1",7801));s.sendall(b"{\"op\":\"hello\",\"protocol\":1,\"joints\":15}\n");s.sendall(b"{\"op\":\"read\"}\n");print(json.loads(s.makefile().readline())["trunk"])'
```

第二条读的是 MuJoCo 自己的躯干世界坐标，与里程计独立。命令 0.15 m/s 时躯干几乎不动、而
`robot.state` 的关节目标摆动只有 0.008 rad，说明是"站着"，不是"走得慢"。

## 深度

`tofd` 也在这个栈里，`cargo xtask sim setup` 建它（`cargo build -p tof`，包名是 `tof`，产物叫 `tofd`），
`up` 把它挂在 `$STATE/tofd.sock` 上：

```sh
"$DAEMONS/target/debug/tofd" --sim "127.0.0.1:$PORT" --socket "$TOFD_SOCK"
```

`--sim` 让 `tofd` 每帧向 body 要一次 `{"op":"tof"}`。body 侧是
`microduck_sim/tof.py`：按传感器 site 的 +x 前 / +y 左 / +z 上投 64 条射线，8×8、45° FOV、4 m，
状态码用 ST 的（`5`/`9` 有效、`255` 无目标）。鸭子头朝下，所以脚下那几行永远是地板——这正是
真机的样子，不是仿真偷懒。

`tofd` 会警告 `the depth stream stays private to tofd`（本机没有 `robot` 组）；同一用户仍可连，
`--tof $STATE/tofd.sock` 就够了。

## 端口

| 端口 | 谁 |
|---|---|
| 7801 | body：舵机位置/速度/IMU/trunk |
| 7901 | body：头相机 UYVY 640×360（4 字节长度前缀） |
| 7902 | body：第三人称 RGB 480×270（9 字节头：长度/宽/高/通道，10 Hz） |
| 8080 | `mediad` 控制台与 `/frame` |

## 训练：很多只假鸭

RL 要的是 episode，MuJoCo 一个机体占一个核、还是实时——不适合上千条。L1 假鸭天生就是个进程：

```sh
cargo run -p agentd-puppet -- --dir /tmp/ducks --instances 16 --speed 5
# <dir>/<n>/duck.sock、<dir>/<n>/map.sock、<dir>/manifest.json
```

每个实例是独立世界——位姿、job、地图、坐姿——走真协议，旁边配一个假 `mapd`。`--speed 5`
表示每墙钟秒 5 仿真秒；没有物理的植物不会把时间搞错，但运动控制器是按 20 ms 节拍整定的，
超过 5 左右 `step`/`goto` 会来回找点而不是停住。高倍速留给 `observe` 密集的场景，不要拿来走路。

`python/rua_env` 就是这层的封装：`DuckEnv` 一条 episode，`EnvPool` 十六条并发，`Task` 给奖励谓词。
训练跑假鸭，MuJoCo（`sim up`）跑评测。

`sim up` 会等 `/frame` 返回一张 PNG 才说栈起来了（最多 30 s），`see` 遇到 `503` 会隔一拍重试一次：
刚启动的相机守护进程只是还没出帧，不是坏了。真坏了的相机依旧得到同一句话，晚 400 ms 而已。

## 平台

| | macOS | Linux |
|---|---|---|
| 开窗口 `--set view=true` | `mjpython`（查看器需主线程） | 普通 python |
| 头相机 `--set camera=true --set media=true` | `brew install gstreamer libnice-gstreamer` | `libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev` |

## 源码

`sim/microduck_sim/` 是 MuJoCo body 的源码（Apache-2.0，来自 `pollen-robotics/microduck` 的固定
commit），随仓库分发。机器人描述（MJCF / 网格 / 执行器参数，约 25 MB）是
CC-BY-NC-SA-4.0，放在它自己的仓库里，即子模块 `vendor/microduck_rl`；`sim/config.toml` 的 `rl =` 指向它（`scenes =` 可以直接
给场景目录。细节见 [`../sim/README.md`](sim.md)、[`../NOTICE.md`](../../NOTICE.md)。

## rest 与 wake

`robot.rest` 让鸭子坐下、断电，并留下坐姿锁存、policy 关闭。重新站起来是三个调用，按此顺序：
`robot.enable`（policy 开始驱动）、`robot.init`（上电、回 home）、`robot.do sit_toggle`
（解除坐姿锁存）。`settle wake` 发的正是这三步，且只在 `robot.policies.sitting` 说需要时才发
`sit_toggle`，所以休息后的鸭子不用重启整栈就能走。
