import sys
from pathlib import Path

from docx import Document
from docx.enum.text import WD_ALIGN_PARAGRAPH, WD_BREAK, WD_LINE_SPACING
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Cm, Pt, RGBColor

OUT_DIR = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.home() / "Desktop" / "Laura软著申请材料"
SHOTS = Path(sys.argv[2]) if len(sys.argv) > 2 else Path.home() / "AppData" / "Local" / "Temp" / "laura_shots"
OUT_DIR.mkdir(parents=True, exist_ok=True)

SOFTWARE_TITLE = "Laura 空间化多智能体AI调度软件 V1.0"
HOLDER_PLACEHOLDER = "【请填写著作权人真实姓名】"


def add_field(paragraph, field_name: str):
    run = paragraph.add_run()
    fld1 = OxmlElement("w:fldChar")
    fld1.set(qn("w:fldCharType"), "begin")
    instr = OxmlElement("w:instrText")
    instr.set(qn("xml:space"), "preserve")
    instr.text = f" {field_name} "
    fld2 = OxmlElement("w:fldChar")
    fld2.set(qn("w:fldCharType"), "separate")
    t = OxmlElement("w:t")
    t.text = "1"
    fld3 = OxmlElement("w:fldChar")
    fld3.set(qn("w:fldCharType"), "end")
    run._r.append(fld1)
    run._r.append(instr)
    run._r.append(fld2)
    run._r.append(t)
    run._r.append(fld3)
    run.font.size = Pt(9)
    run.font.name = "宋体"


def style_run(run, size=10.5, bold=False, font="宋体", color=None):
    run.font.size = Pt(size)
    run.bold = bold
    run.font.name = font
    run._element.rPr.rFonts.set(qn("w:eastAsia"), font)
    if color:
        run.font.color.rgb = RGBColor(*color)


def setup_doc() -> Document:
    doc = Document()
    sec = doc.sections[0]
    sec.page_width = Cm(21.0)
    sec.page_height = Cm(29.7)
    sec.top_margin = Cm(2.5)
    sec.bottom_margin = Cm(2.5)
    sec.left_margin = Cm(2.6)
    sec.right_margin = Cm(2.6)
    sec.different_first_page_header_footer = True

    normal = doc.styles["Normal"]
    normal.font.name = "宋体"
    normal.font.size = Pt(10.5)
    normal._element.rPr.rFonts.set(qn("w:eastAsia"), "宋体")
    normal.paragraph_format.line_spacing = 1.5

    header = sec.header
    hp0 = header.paragraphs[0]
    table = header.add_table(rows=1, cols=2, width=Cm(15.8))
    table.autofit = False
    table.columns[0].width = Cm(12.6)
    table.columns[1].width = Cm(3.2)
    table.cell(0, 0).width = Cm(12.6)
    table.cell(0, 1).width = Cm(3.2)
    lp = table.cell(0, 0).paragraphs[0]
    rp = table.cell(0, 1).paragraphs[0]
    rp.alignment = WD_ALIGN_PARAGRAPH.RIGHT
    style_run(lp.add_run(f"{SOFTWARE_TITLE}  使用说明书"), size=9)
    style_run(rp.add_run("第 "), size=9)
    add_field(rp, "PAGE")
    style_run(rp.add_run(" 页  共 "), size=9)
    add_field(rp, "NUMPAGES")
    style_run(rp.add_run(" 页"), size=9)
    for cell in table.rows[0].cells:
        tcPr = cell._tc.get_or_add_tcPr()
        tcBorders = OxmlElement("w:tcBorders")
        for edge in ("top", "left", "bottom", "right"):
            el = OxmlElement(f"w:{edge}")
            el.set(qn("w:val"), "none")
            tcBorders.append(el)
        tcPr.append(tcBorders)
    header._element.remove(hp0._element)
    return doc


def h1(doc, text):
    p = doc.add_paragraph()
    p.paragraph_format.space_before = Pt(14)
    p.paragraph_format.space_after = Pt(8)
    p.paragraph_format.keep_with_next = True
    style_run(p.add_run(text), size=15, bold=True, font="微软雅黑", color=(30, 41, 59))


def h2(doc, text):
    p = doc.add_paragraph()
    p.paragraph_format.space_before = Pt(10)
    p.paragraph_format.space_after = Pt(5)
    p.paragraph_format.keep_with_next = True
    style_run(p.add_run(text), size=12.5, bold=True, font="微软雅黑", color=(37, 99, 235))


def para(doc, text, indent=True):
    p = doc.add_paragraph()
    p.paragraph_format.space_after = Pt(4)
    if indent:
        p.paragraph_format.first_line_indent = Pt(21)
    style_run(p.add_run(text), size=10.5)
    return p


def bullet(doc, text):
    p = doc.add_paragraph()
    p.paragraph_format.left_indent = Pt(18)
    p.paragraph_format.space_after = Pt(3)
    style_run(p.add_run("• " + text), size=10.5)


def figure(doc, filename, caption):
    p = doc.add_paragraph()
    p.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p.paragraph_format.space_before = Pt(6)
    p.paragraph_format.space_after = Pt(2)
    p.paragraph_format.keep_with_next = True
    p.add_run().add_picture(str(SHOTS / filename), width=Cm(15.2))
    cap = doc.add_paragraph()
    cap.alignment = WD_ALIGN_PARAGRAPH.CENTER
    cap.paragraph_format.space_after = Pt(8)
    style_run(cap.add_run(caption), size=9.5, bold=True, color=(71, 85, 105))


def build_manual():
    doc = setup_doc()

    for _ in range(3):
        doc.add_paragraph()
    p = doc.add_paragraph()
    p.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p.paragraph_format.space_after = Pt(6)
    style_run(p.add_run("Laura 空间化多智能体AI调度软件"), size=22, bold=True, font="微软雅黑")
    p2 = doc.add_paragraph()
    p2.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p2.paragraph_format.space_after = Pt(6)
    style_run(p2.add_run("V1.0"), size=16, bold=True, font="微软雅黑")
    for _ in range(1):
        doc.add_paragraph()
    p3 = doc.add_paragraph()
    p3.alignment = WD_ALIGN_PARAGRAPH.CENTER
    p3.paragraph_format.space_after = Pt(6)
    style_run(p3.add_run("使  用  说  明  书"), size=26, bold=True, font="微软雅黑", color=(37, 99, 235))
    for _ in range(4):
        doc.add_paragraph()
    for label, val, warn in [
        ("软件名称：", "Laura 空间化多智能体AI调度软件", False),
        ("版 本 号：", "V1.0", False),
        ("著作权人：", HOLDER_PLACEHOLDER, True),
        ("编制日期：", "2026 年 12 月", False),
    ]:
        p = doc.add_paragraph()
        p.alignment = WD_ALIGN_PARAGRAPH.CENTER
        p.paragraph_format.space_after = Pt(8)
        style_run(p.add_run(label + val), size=13, bold=warn, color=(220, 38, 38) if warn else None)
    doc.add_page_break()

    h1(doc, "目  录")
    toc = [
        "1  软件概述",
        "2  运行环境与安装启动",
        "3  功能模块与操作说明",
        "    3.1  秘书工作台（3D 空间与空间指挥台）",
        "    3.2  活工作流与多空间管理",
        "    3.3  资产台账",
        "    3.4  用量统计与额度同步",
        "    3.5  网关与编程工具接入",
        "4  典型操作流程",
        "5  注意事项与常见问题",
    ]
    for item in toc:
        p = doc.add_paragraph()
        p.paragraph_format.space_after = Pt(6)
        style_run(p.add_run(item), size=11.5)
    doc.add_page_break()

    h1(doc, "1  软件概述")
    h2(doc, "1.1  编写目的")
    para(doc, "本说明书用于指导用户安装、配置和使用 Laura 空间化多智能体AI调度软件（以下简称“Laura”），帮助用户了解软件的各项功能模块、操作流程及注意事项。")
    h2(doc, "1.2  软件简介")
    para(doc, "Laura 是一款运行在本地桌面端的多模型调度与订阅额度管理软件。软件将用户持有的各类模型订阅账号、应用程序接口（API）渠道及免密钥公共渠道统一纳入“账号—渠道—额度池—模型”四层资产台账，并提供本地兼容网关与三维（3D）空间工作台。用户在同一空间内下达目标后，软件可将目标自动拆解为多个独立子任务，分派给合适的模型渠道执行，经独立审查合格后将成果向上合并，形成可追溯、可干预的任务闭环。")
    h2(doc, "1.3  核心特点")
    bullet(doc, "四层资产台账：统一管理账号、渠道、额度池与模型能力标签，密钥采用 Windows DPAPI 本地加密存储。")
    bullet(doc, "额度感知路由：内置七种路由策略，实时结合额度水位、成本、速度与近期错误率选择渠道，同档额度耗尽时默认拦截提示，不静默跨档降级。")
    bullet(doc, "活工作流引擎：支持目标向下拆解、自包含派单、独立模型审查、合格向上合并与不合格自动换人重试。")
    bullet(doc, "3D 空间工作台：基于 WebGL 与 CSS3D 构建沉浸式空间界面，支持角色行走、跳跃、环视与悬浮式空间指挥台。")
    bullet(doc, "本地沙箱与兼容网关：支持在项目目录内读写文件与执行命令，高危命令需人工审批；提供本地 OpenAI / Anthropic 兼容接口。")

    h1(doc, "2  运行环境与安装启动")
    h2(doc, "2.1  运行环境")
    bullet(doc, "操作系统：Windows 10 / Windows 11（64 位，需具备 WebView2 运行时）。")
    bullet(doc, "硬件要求：内存 8GB 及以上，支持硬件加速的图形显示环境，可用磁盘空间 2GB 及以上。")
    bullet(doc, "网络环境：可访问所配置的模型服务接口；使用网页桥同步额度时需本机安装 Microsoft Edge 浏览器及 Node.js 运行环境。")
    h2(doc, "2.2  启动与数据存储")
    para(doc, "安装完成后，双击桌面或安装目录中的 laura.exe 即可启动软件。启动后软件自动在本地回环地址（127.0.0.1:18787）启动兼容网关，并在系统托盘显示 Laura 图标。关闭主窗口时软件最小化至系统托盘继续运行，可通过托盘菜单选择“显示主窗口”或“退出”。")
    para(doc, "软件的全部业务数据（账号、渠道、额度池、模型、任务与空间记录）均保存在本机应用数据目录（%APPDATA%\\laura\\data.db）中，不会主动上传至任何第三方服务器。")

    h1(doc, "3  功能模块与操作说明")
    h2(doc, "3.1  秘书工作台（3D 空间与空间指挥台）")
    para(doc, "启动软件后默认进入“秘书工作台”。工作台以 3D 空间呈现当前任务的工作流，用户出生点位于空间指挥台前，脚下为网格地面，上方悬浮父级任务卡与对话面板。")
    bullet(doc, "视角与移动：按住鼠标左键或右键拖动可环视四周；按 W/A/S/D 在地面行走，按空格键跳跃，按住 Shift 键加速奔跑，滚动鼠标滚轮调节移动速度，按 R 键或点击“回出生点”返回初始位置。点击“沉浸漫游”可锁定鼠标自由环视，按 Esc 键退出。")
    bullet(doc, "空间指挥台：悬浮于空间前方的半透明面板，展示用户与调度秘书的对话记录，提供指令输入框、路由策略切换、自动执行开关、派生、强制结束及生成计划按钮。输入框聚焦时自动屏蔽移动按键，避免误操作。")
    figure(doc, "01_workspace.png", "图 1  秘书工作台 3D 空间与空间指挥台")

    h2(doc, "3.2  活工作流与多空间管理")
    para(doc, "同一个目标在同一个 3D 空间内持续拆解生长，不同目标存放在相互独立的空间中。父级任务卡（红框）下方连接父级统筹对话板（蓝框）；拆解出的子任务卡排列在右侧，各自连接独立的派单与审查对话板。")
    bullet(doc, "空间切换：点击左上角“空间切换器”，可搜索并切换至任意历史空间，或点击“+ 新空间”创建独立空间。")
    bullet(doc, "目录绑定：点击右上角“目录”按钮可为当前空间绑定本地工作目录，作为模型读写代码与执行测试的沙箱范围。")
    bullet(doc, "过程干预：任务执行中可强制结束、插入新指令，或在任务完成后派生新空间继续迭代。")
    figure(doc, "02_workflow.png", "图 2  活工作流父子任务拆解与对话面板")
    figure(doc, "03_spaces.png", "图 3  空间切换器与多空间管理")

    h2(doc, "3.3  资产台账")
    para(doc, "点击顶部导航“资产台账”进入资产管理界面。页面按账号分组展示其下的渠道卡片，点击卡片可展开查看额度池与模型明细。")
    bullet(doc, "新增账号与渠道：点击“新增账号”创建账号，再在账号下点击“+ 渠道”添加 API 渠道或网页桥渠道。")
    bullet(doc, "额度池与模型：在展开的渠道详情中可添加额度池（免费池、计费池、窗口池）及具体模型，并标注擅长领域与成本档位。")
    bullet(doc, "连通性测试：保存渠道后可点击“测试”按钮验证接口连通性。")
    figure(doc, "04_assets.png", "图 4  资产台账管理界面")

    h2(doc, "3.4  用量统计与额度同步")
    para(doc, "点击顶部导航“用量统计”进入用量界面。页面顶部展示累计调用次数、输入与输出 Token 总量；中部展示各额度池的 5 小时窗口、周/月度窗口消耗比例、余额及熔断状态；底部展示最近调用日志。")
    bullet(doc, "自动校准：软件每 5 分钟自动同步支持官方接口的额度池水位，遇到上游限流（HTTP 429）时按返回的重置时间自动冷却。")
    bullet(doc, "手动同步：点击“同步 5h/7天（API）”或“同步月度总池（网页）”可立即刷新额度状态。")
    figure(doc, "05_usage.png", "图 5  用量统计与额度池消耗界面")

    h2(doc, "3.5  网关与编程工具接入")
    para(doc, "点击顶部导航“网关与接入”进入网关配置界面。页面展示本地网关运行状态、OpenAI 兼容地址、Anthropic 兼容地址及本地访问令牌。")
    bullet(doc, "客户端接入：将编程工具的 Base URL 指向本地网关地址，并填入本地令牌，即可使用 auto、auto-pro、auto-fast 等模型别名按策略自动路由。")
    bullet(doc, "策略与预览：在“路由策略”区域可切换全局默认策略，并通过“实时路由顺序预览”查看当前各候选渠道的得分与排序。")
    figure(doc, "06_gateway.png", "图 6  网关状态、接入配置与路由预览界面")

    h1(doc, "4  典型操作流程")
    bullet(doc, "第一步：在“资产台账”中新增账号与渠道，填入 API 密钥或完成网页桥登录，添加额度池与模型并测试连通性。")
    bullet(doc, "第二步：进入“秘书工作台”，点击“+ 新空间”，点击右上角“目录”绑定项目工作目录。")
    bullet(doc, "第三步：在空间指挥台输入目标（如“设计并实现一个带倒计时和提醒功能的命令行工具”），按 Enter 键生成计划。")
    bullet(doc, "第四步：确认计划后，软件自动拆解子任务并分派模型渠道执行；如遇高危命令，在指挥台点击“允许”或“拒绝”。")
    bullet(doc, "第五步：查看各子任务的交付与审查结果，全部合格后父级任务自动合并；可继续追加指令或派生新空间。")

    h1(doc, "5  注意事项与常见问题")
    bullet(doc, "隐私保护：请勿将本机数据目录（data.db）或 bridge 目录下的浏览器会话文件夹（profile、ds-profile）分享给他人，其中包含本地加密密钥与登录状态。")
    bullet(doc, "额度耗尽：当某模型同档额度全部耗尽时，网关会返回明确提示并暂停调用，不会静默切换至更低档位；用户可等待额度重置或临时授权降级。")
    bullet(doc, "视角异常：在 3D 空间中迷失方向时，按 R 键即可回到当前空间的出生点。")

    path = OUT_DIR / "Laura_V1.0_使用说明书.docx"
    doc.save(path)
    print(f"Saved: {path}")


def build_form_draft():
    doc = setup_doc()
    h1(doc, "Laura 计算机软件著作权登记申请表填写草稿")
    para(doc, "说明：以下内容按中国版权保护中心网上登记系统的字段整理，可直接复制填写。红色标注项需申请人按实际情况补充。", indent=False)

    rows = [
        ("软件全称", "Laura 空间化多智能体AI调度软件", "软著全称须以“软件”“系统”或“平台”结尾，不能仅用英文名 Laura"),
        ("软件简称", "Laura", "可与全称一致或填简称，也可留空"),
        ("版本号", "V1.0", "首次登记建议填 V1.0"),
        ("软件分类", "应用软件", "按实际用途选择"),
        ("开发方式", "独立开发", "个人独立完成选此项"),
        ("权利取得方式", "原始取得", "非受让、继承或承受"),
        ("权利范围", "全部权利", "含发表权、署名权、修改权、复制权、发行权、信息网络传播权等"),
        ("开发完成日期", "2026-12-15（可按实际修改）", "填写代码基本定稿的日期"),
        ("首次发表日期", "未发表", "私有仓库未公开发布可选未发表；若已公开发布则填实际日期"),
        ("硬件环境", "x86-64 架构 PC，内存 8GB 及以上，支持硬件加速的显示设备", ""),
        ("软件环境", "Windows 10/11（64 位，WebView2 运行时）；开发环境 Node.js 18+、Rust stable", ""),
        ("编程语言", "Rust、TypeScript、JavaScript、CSS", "按实际使用的语言勾选/填写"),
        ("源程序量", "约 8800 行", "不含第三方依赖与构建产物"),
    ]
    table = doc.add_table(rows=1, cols=3)
    table.style = "Table Grid"
    hdr = table.rows[0].cells
    for i, t in enumerate(["字段", "建议填写内容", "备注"]):
        style_run(hdr[i].paragraphs[0].add_run(t), size=10.5, bold=True)
    for k, v, note in rows:
        cells = table.add_row().cells
        style_run(cells[0].paragraphs[0].add_run(k), size=10, bold=True)
        warn = "【" in v or "可按实际" in v
        style_run(cells[1].paragraphs[0].add_run(v), size=10, color=(220, 38, 38) if warn else None)
        style_run(cells[2].paragraphs[0].add_run(note), size=9.5, color=(71, 85, 105))

    h2(doc, "主要功能简介（200 字以内，可直接填入系统）")
    para(doc, "本软件是一款本地桌面端多模型调度与额度管理工具。软件将模型订阅、API 渠道与免 Key 渠道统一为账号、渠道、额度池、模型四层台账，提供七种路由策略与本地兼容网关。用户可在 3D 空间工作台中按空间管理不同目标，软件自动将目标拆解为子任务并分派模型执行，经独立审查后向上合并，支持本地目录沙箱读写与高危命令审批，并提供用量统计与官方额度同步功能。", indent=False)

    h2(doc, "技术特点（200 字以内，可直接填入系统）")
    para(doc, "采用 Tauri 桌面框架与 Rust 异步网关，结合四层额度台账与实时水位校准实现防静默降级路由；设计活工作流引擎，支持自包含派单、独立模型品控审查、合格向上合并与失败换人重试；前端基于 WebGL 与 CSS3D 构建可行走、可跳跃的 3D 空间交互界面；密钥采用 Windows DPAPI 本地加密存储，保障用户资产安全。", indent=False)

    h2(doc, "网上申请操作步骤")
    steps = [
        "1. 打开中国版权保护中心网上登记系统登录页：https://register.ccopyright.com.cn/login.html （注意：直接访问不带路径的根域名会被 WAF 拦截为 403，也可先打开官网 https://www.ccopyright.com.cn/ 再点“登记入口”），注册个人账号并完成身份证实名认证（通常 1–3 个工作日审核）。",
        "2. 进入“计算机软件著作权登记申请（R11）”，按上表填写软件信息与申请人信息（著作权人姓名、身份证号须与实名认证一致）。",
        "3. 上传鉴别材料：①《Laura_V1.0_源程序.pdf》（共 60 页）；②《Laura_V1.0_使用说明书.pdf》（含封面与截图，先将封面著作权人替换为你的真实姓名后再导出 PDF）。",
        "4. 确认信息无误后提交，在线打印《计算机软件著作权登记申请表》签章页，申请人亲笔签名后按系统要求上传扫描件或邮寄。",
        "5. 等待受理与审查（普通件约 30–60 个工作日），审查通过后可在线下载或领取电子/纸质登记证书。",
    ]
    for s in steps:
        para(doc, s, indent=False)

    path = OUT_DIR / "Laura_V1.0_软著申请表填写草稿.docx"
    doc.save(path)
    print(f"Saved: {path}")


if __name__ == "__main__":
    if (SHOTS / "01_workspace.png").exists():
        build_manual()
    else:
        print("Screenshots not found, skipping manual rebuild (existing manual files kept).")
    build_form_draft()
