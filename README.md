# serialAI 快速使用与 AI Agent 对接指南

> **serialAI** 是一款面向嵌入式工程师与 AI 协同的**多串口与 SSH 协同工作台**。  
> 支持在统一毫秒时间线上聚合多核（SOC + MCU）串口日志、提供 MobaXterm 级交互终端（带滚轮悬停与全屏应用降噪），并原生提供完善的 RESTful 与 WebSocket 接口，专为外部 AI Agent、自动化测试脚本和大语言模型（LLM）集成设计。

---

## 目录
1. [快速启动](#一快速启动)
2. [核心交互特色（人类工程师体验）](#二核心交互特色人类工程师体验)
3. [内置交互式 API 手册（拒绝盲盒）](#三内置交互式-api-手册拒绝盲盒)
4. [完整 API 接口与数据字典速查](#四完整-api-接口与数据字典速查)
5. [AI Agent 对接方案与 Python 实战示例](#五ai-agent-对接方案与-python-实战示例)
   - [模式 1：RESTful API 轮询与排障（推荐）](#模式-1restful-api-轮询与排障推荐)
   - [模式 2：WebSocket 实时事件流监听守护进程](#模式-2websocket-实时事件流监听守护进程)
   - [模式 3：标准 LLM Function Calling 声明](#模式-3标准-llm-function-calling-声明)

---

## 一、快速启动

在 Windows 本地环境下运行：

```powershell
# 1. 进入项目根目录
cd d:\software\serialAI

# 2. 编译并运行服务
cargo run
```

服务就绪后访问：
* **Web UI 工作台**：`http://127.0.0.1:8080`
* **WebSocket 实时流**：`ws://127.0.0.1:8080/ws`
* **RESTful 开放接口**：`http://127.0.0.1:8080/api/*`

> 💡 **开箱体验**：系统启动时会自动预置挂载 `COM1_SOC` 与 `COM2_MCU` 两个虚拟仿真测试桩，即使未插入任何硬件板卡，打开浏览器即可直接体验多串口时序混合交替打印。

---

## 二、核心交互特色（人类工程师体验）

1. **多串口全局瀑布流（Global View）**：
   - 统一毫秒时钟基准，将所有勾选订阅的串口数据按真实时序混合排列，附带 `[端口名]` 与 `HH:MM:SS.mmm` 时间戳。
   - 完美适用于 SOC 与 MCU 跨核通信（IPC / SPI / UART）调试，精准观察“谁先发、谁后发、响应时延多少”。
2. **MobaXterm 风格滚轮悬停与自动恢复流**：
   - **滚轮上滑锁定**：在独立交互终端中向上滑动鼠标滚轮，立即**锁定当前行暂停跟随**，弹出未读计数胶囊，新日志在后台缓冲绝不拽跑视口；
   - **划到底部恢复**：滚轮滑回最底部或敲击键盘输入时，自动解除锁定并恢复实时流式跟随。
3. **原生 xterm.js 交互终端 + 智能按键聚合**：
   - 支持全屏交互程序（`vi`、`top`、`nano`、Tab 补全、Ctrl+C）；
   - **智能输入聚合**：终端敲击命令时，字符在终端实时显示，按行日志流持续聚合直到敲击回车，不再把单字符（`v`、`i`）拆碎成独立行；
   - **全屏 TUI 降噪**：自动感知 Alternate Screen 切换，过滤 `vi` 的空白行波浪号（`~`）与屏幕重绘杂音，并在日志流中生成干净的进出状态标识。
4. **Win32 硬件串口即插即用枚举**：
   - 一键扫描物理硬件，支持 FTDI、CH340、CP2102、STM32 虚拟串口等各类 USB 转串口适配器，支持自由切换波特率。
5. **远程 SSH 终端时序对齐**：
   - 支持建立 SSH 远程 Linux 终端通道，输出的每一行日志同样打上精确毫秒时间戳，与 MCU 硬件串口在同一瀑布流中时序对齐。
6. **二进制 / HEX 模式（Wireshark 级十六进制与明文双栏）**：
   - **窗口独立切换**：每个串口窗口独立切换【文本模式】与【HEX 模式】（如 COM3 保持 Linux Shell，COM5 切换为二进制协议抓包）；
   - **Wireshark 级 HexDump**：左侧 16 字节十六进制分组（8+8），右侧对齐 ASCII 解码（非可打印字符显示浅灰点 `.`），杜绝控制字符/乱码破坏终端排版；
   - **HEX 发送与快捷指令**：支持输入十六进制字符串（如 `55 AA 01 02` 或 `0xA0 0x01`）直接向物理/虚拟串口下发原始二进制数据包；快捷指令库支持标记为 HEX 类型。

---

## 三、内置交互式 API 手册（拒绝盲盒）

Web 工作台顶部导航栏右侧原生内置 **「📖 API 手册」** 交互按钮：

* **全接口透明化**：完整列出 `GET /api/ports`、`POST /api/ports/open`、`POST /api/ports/send`、`GET /api/history` 等所有端点参数说明与 JSON 结构；
* **一键复制 cURL**：每条接口配备预置好参数的 cURL 复制按钮，随时在终端或脚本中测试；
* **▶️ 在线快速测试**：直接在界面中点击测试按钮，前端实时发起真实网络请求并展示格式化 JSON 响应，让接口联调所见即所得，彻底消除黑盒盲盒！

---

## 四、完整 API 接口与数据字典速查

### 1. HTTP RESTful 接口列表

| 路径 | 方法 | 功能说明 | 请求参数 / Body | 返回格式 |
| :--- | :--- | :--- | :--- | :--- |
| `/api/help` | `GET` | **🤖 AI Agent 一键自描述全量工具字典 (Function Calling)** | 无 (别名 `/api/schema`) | `{ "service": "serialAI", "tools": [...], "data_dictionary": {...} }` |
| `/api/ports` | `GET` | 查询系统所有物理、SSH与候选连接状态 | 无 | `[ { "port_name": "COM1", "is_open": true, "is_candidate": true, ... } ]` |
| `/api/ports/add_candidate` | `POST` | 添加设备到会话候选池 (默认就绪未连接) | `{"port_name": "COM3", "baud_rate": 115200}` 或 SSH 信息 | `{"success": true, "message": "..."}` |
| `/api/ports/open` | `POST` | 打开/连接指定串口 | `{"port_name": "COM3", "baud_rate": 115200, "is_mock": false}` | `{"success": true, "message": "..."}` |
| `/api/ports/close` | `POST` | 关闭指定串口或断开 SSH 会话 | `{"port_name": "COM3"}` | `{"success": true, "message": "..."}` |
| `/api/ports/remove` | `POST` | 从会话候选池彻底删除指定设备 | `{"port_name": "COM3"}` | `{"success": true, "message": "..."}` |
| `/api/ssh/open` | `POST` | 建立远程 SSH 终端会话 (支持配置密码免输) | `{"host": "192.168.1.100", "port": 22, "username": "root"}` | `{"success": true, "port_name": "..."}` |
| `/api/ports/send` | `POST` | 向端口异步投递控制指令 (支持文本或 HEX 二进制) | `{"port_id": "COM1", "command": "55 AA 01", "is_hex": true}` | `{"success": true, "message": "..."}` |
| `/api/ports/exec` | `POST` | **⚡【大模型专属】同步执行指令并获取标准输出 (自动清洗ANSI/回显/提示符，极度省Token)** | `{"port_id": "COM1", "command": "ls -la", "timeout_ms": 5000}` | `{"success": true, "output": "...", "duration_ms": 68}` |
| `/api/history` | `GET` | 拉取历史时序日志 (含 `hex` 十六进制字段) | Query: `ports=COM1,COM2&tail=50` (可选) | `[ SerialEvent, ... ]` |
| `/api/ports/backlog` | `GET` | 获取指定串口完整的原始 ANSI 屏幕流 | Query: `port=COM1` | `{"port_id": "COM1", "data": "..."}` |
| `/api/ports/backlog/clear` | `POST` | 清空指定串口在后端的原始终端回放缓存 | Query: `port=COM1` | `{"success": true, "cleared": "COM1"}` |
| `/api/ai/diagnose` | `POST` | 触发后端特征诊断与健康度评估 | `{"port_id": "COM1"}` (可选) | `{"success": true, "report": "..."}` |

### 2. WebSocket 实时双向流 (`ws://127.0.0.1:8080/ws`)

* **客户端上行指令**：
  * 订阅端口：`{"type": "subscribe", "ports": ["COM1_SOC", "COM2_MCU"]}`
  * 发送文本指令：`{"type": "send", "port_id": "COM1_SOC", "command": "dmesg", "source": "ai_tx", "is_hex": false}`
  * 发送 HEX 二进制：`{"type": "send_hex", "port_id": "COM1_SOC", "hex": "55 AA 01 02 FF"}`
  * 发送原始字节流：`{"type": "send_raw", "port_id": "COM1_SOC", "data": "ls\r\n"}`
* **服务端下行推送**：
  * 单条事件：`{"type": "event", "id": 1024, "port_id": "COM1", "timestamp_ms": 1728368945123, "time_str": "14:20:15.123", "source": "device_rx", "text": "...", "hex": "31 32 33 0a"}`
  * 历史批量：`{"type": "history", "events": [...]}`
  * 状态同步：`{"type": "ports_update", "ports": [...]}`

### 3. 数据字典：消息来源 (`source`)

| `source` 标识 | 业务含义 | 前端展现特点 |
| :--- | :--- | :--- |
| `device_rx` | 硬件或模拟设备发出的行日志 | 基础日志流，带时间戳与端口名 |
| `device_raw` | 设备发出的原始未分行字节流 | 供 xterm 终端渲染，支持颜色与全屏光标 |
| `human_tx` | 人类工程师在网页输入框下发的命令 | 标记 `[人类指令]` |
| `ai_tx` | **外部 AI Agent 或自动化脚本发送的指令** | **高亮紫色呈现，附带专属 `[AI指令]` 徽标** |
| `ai_insight` | AI 模块生成的诊断分析或警报建议 | 醒目诊断报告卡片 |
| `system` | 系统级提示（串口开启、断开等） | 状态通知标识 |

---

## 五、AI Agent 对接方案与 Python 实战示例

### 模式 1：RESTful API 同步执行与标准输出获取（大模型专属推荐 ⭐⭐⭐⭐⭐）

针对外部大模型（OpenAI、Claude、DeepSeek、Ollama、LangChain Agent 等），`serialAI` 提供了 **原子化同步执行端点 `/api/ports/exec`**：单次调用即可直接获取纯净标准输出（stdout），无需编写轮询，自动消除 ANSI 乱码与 Shell 提示符，极度节约 Token！

```python
import requests

BASE_URL = "http://127.0.0.1:8080"

def execute_command(port_id: str, cmd: str) -> str:
    """
    大模型同步指令调用函数：单次往返直接获取命令输出
    自动剥离终端回显、ANSI 颜色控制码与 Linux BusyBox 提示符，极大节约 Token！
    """
    resp = requests.post(f"{BASE_URL}/api/ports/exec", json={
        "port_id": port_id,
        "command": cmd,
        "timeout_ms": 5000,     # 最大硬超时 (毫秒)
        "wait_silence_ms": 300, # 尾部静默截断窗口 (毫秒)
        "clean_output": True    # 自动净化为纯文本
    })
    data = resp.json()
    if data.get("success"):
        return data.get("output", "")
    else:
        raise RuntimeError(data.get("message", "执行失败"))

if __name__ == "__main__":
    print("🚀 [AI] 正在向开发板发送 'ls -la /var' 并获取标准输出...")
    files = execute_command("COM1_SOC", "ls -la /var")
    print(f"✅ 执行结果:\n{files}")

    print("\n🚀 [AI] 正在读取系统 CPU 与内存信息...")
    cpu_info = execute_command("COM1_SOC", "cat /proc/cpuinfo | grep 'model name' | head -n 1")
    print(f"✅ 执行结果:\n{cpu_info}")
```

---

### 模式 2：WebSocket 实时事件流监听守护进程

适合毫秒级流式响应的后台常驻 Agent（需 `pip install websockets`）：

```python
import asyncio
import json
import websockets

WS_URL = "ws://127.0.0.1:8080/ws"

async def ai_stream_listener():
    async with websockets.connect(WS_URL) as ws:
        print("🔗 成功连接到 serialAI WebSocket 实时流")
        
        # 1. 订阅目标端口
        await ws.send(json.dumps({
            "type": "subscribe",
            "ports": ["COM1_SOC", "COM2_MCU"]
        }))
        
        # 2. 持续接收广播事件
        async for message in ws:
            event = json.loads(message)
            if event.get("type") == "event":
                port = event.get("port_id")
                text = event.get("text", "")
                source = event.get("source")
                
                # 仅分析设备发出的行日志
                if source == "device_rx":
                    if "HardFault" in text or "Kernel panic" in text:
                        print(f"🔥 [{port}] 捕获严重硬件故障！立即响应...")
                        await ws.send(json.dumps({
                            "type": "send",
                            "port_id": port,
                            "command": "reboot",
                            "source": "ai_tx"
                        }))

if __name__ == "__main__":
    asyncio.run(ai_stream_listener())
```

---

### 模式 3：标准 LLM Function Calling 声明

在向 OpenAI / Claude / DeepSeek / Ollama 发起对话时，可直接挂载以下工具声明：

```json
[
  {
    "type": "function",
    "function": {
      "name": "execute_serial_command",
      "description": "【核心工具】向指定的开发板串口或 SSH 终端下发 Shell 指令并同步获取执行结果文本 (已自动剔除 ANSI 颜色码、命令回显与提示符，极省 Token)",
      "parameters": {
        "type": "object",
        "properties": {
          "port_id": {
            "type": "string",
            "description": "目标端口名称，例如 'COM5' 或 'SSH:192.168.1.100'"
          },
          "command": {
            "type": "string",
            "description": "要下发的 Shell 指令，例如 'ls -la'、'dmesg | tail -n 20'、'cat /proc/meminfo'"
          },
          "timeout_ms": {
            "type": "integer",
            "description": "最大超时时间毫秒数，默认 5000"
          }
        },
        "required": ["port_id", "command"]
      }
    }
  },
  {
    "type": "function",
    "function": {
      "name": "get_serial_logs",
      "description": "获取开发板多串口聚合时序日志，支持按端口过滤和设置读取行数",
      "parameters": {
        "type": "object",
        "properties": {
          "ports": {
            "type": "string",
            "description": "关注的端口名称，多个用逗号隔开，例如 'COM1_SOC,COM2_MCU'。缺省表示全部"
          },
          "tail": {
            "type": "integer",
            "description": "读取最近几条日志，默认 30 条"
          }
        }
      }
    }
  }
]
```
