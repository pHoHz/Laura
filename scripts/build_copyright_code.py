import os
import re
import sys
from pathlib import Path

from docx import Document
from docx.enum.text import WD_ALIGN_PARAGRAPH, WD_BREAK, WD_LINE_SPACING
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Cm, Pt

ROOT = Path(__file__).resolve().parents[1]
OUT_DIR = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "copyright_out"
OUT_DIR.mkdir(parents=True, exist_ok=True)

FILES = [
    "src-tauri/src/main.rs",
    "src-tauri/src/lib.rs",
    "src/main.ts",
    "src/workflow3d.ts",
    "src/api.ts",
    "src-tauri/src/workflow.rs",
    "src-tauri/src/secretary.rs",
    "src-tauri/src/router.rs",
    "src-tauri/src/gateway.rs",
    "src-tauri/src/db.rs",
    "src-tauri/src/models.rs",
    "src-tauri/src/protocol.rs",
    "src-tauri/src/quota.rs",
    "src-tauri/src/crypto.rs",
    "src-tauri/src/workspace.rs",
    "src-tauri/src/bridge.rs",
    "src/api.ts",
    "bridge/kimi_web.mjs",
    "bridge/deepseek_web.mjs",
    "src/styles.css",
]

SOFTWARE_TITLE = "Laura 空间化多智能体AI调度软件 V1.0"


def strip_rust_tests(text: str) -> str:
    lines = text.splitlines()
    out = []
    skip_depth = None
    depth = 0
    for line in lines:
        if skip_depth is None and re.search(r"#\s*\[\s*cfg\(test\)\s*\]", line):
            skip_depth = depth
            continue
        depth += line.count("{") - line.count("}")
        if skip_depth is not None:
            if depth <= skip_depth:
                skip_depth = None
            continue
        out.append(line)
    return "\n".join(out)


def sanitize(line: str) -> str:
    line = line.replace("F:\\code\\ai-router", "D:\\projects\\laura")
    line = line.replace("F:/code/ai-router", "D:/projects/laura")
    line = re.sub(r"[Aa]dministrator", "user", line)
    line = re.sub(r"ark-[0-9a-fA-F-]{12,}", "ark-********", line)
    line = re.sub(r"sk-[A-Za-z0-9]{16,}", "sk-********", line)
    return line.rstrip()


def collect_lines():
    all_lines = []
    seen = set()
    for rel in FILES:
        if rel in seen:
            continue
        seen.add(rel)
        p = ROOT / rel
        if not p.exists():
            continue
        text = p.read_text(encoding="utf-8")
        if rel.endswith(".rs"):
            text = strip_rust_tests(text)
        file_lines = []
        for raw in text.splitlines():
            s = sanitize(raw)
            if not s.strip():
                continue
            if len(s) > 110:
                s = s[:110]
            file_lines.append(s)
        if file_lines:
            comment = "#" if rel.endswith((".mjs", ".py")) else "//"
            all_lines.append(f"{comment} ===== {rel} =====")
            all_lines.extend(file_lines)
    return all_lines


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


def build_docx(lines: list[str], dest: Path):
    doc = Document()
    sec = doc.sections[0]
    sec.page_width = Cm(21.0)
    sec.page_height = Cm(29.7)
    sec.top_margin = Cm(2.1)
    sec.bottom_margin = Cm(1.8)
    sec.left_margin = Cm(1.8)
    sec.right_margin = Cm(1.8)
    sec.header_distance = Cm(1.0)

    normal = doc.styles["Normal"]
    normal.font.name = "Consolas"
    normal.font.size = Pt(8)
    normal._element.rPr.rFonts.set(qn("w:eastAsia"), "宋体")
    pf = normal.paragraph_format
    pf.space_before = Pt(0)
    pf.space_after = Pt(0)
    pf.line_spacing_rule = WD_LINE_SPACING.EXACTLY
    pf.line_spacing = Pt(10.5)

    header = sec.header
    hp0 = header.paragraphs[0]
    hp0.paragraph_format.space_after = Pt(0)
    hp0.paragraph_format.line_spacing = Pt(1)
    table = header.add_table(rows=1, cols=2, width=Cm(17.4))
    table.autofit = False
    table.columns[0].width = Cm(12.4)
    table.columns[1].width = Cm(5.0)
    lp = table.cell(0, 0).paragraphs[0]
    lp.alignment = WD_ALIGN_PARAGRAPH.LEFT
    lp.paragraph_format.space_after = Pt(0)
    rp = table.cell(0, 1).paragraphs[0]
    rp.alignment = WD_ALIGN_PARAGRAPH.RIGHT
    rp.paragraph_format.space_after = Pt(0)

    def style_run(run):
        run.font.size = Pt(9)
        run.font.name = "宋体"
        run._element.rPr.rFonts.set(qn("w:eastAsia"), "宋体")

    style_run(lp.add_run(f"{SOFTWARE_TITLE}  源程序"))
    style_run(rp.add_run("第 "))
    add_field(rp, "PAGE")
    style_run(rp.add_run(" 页  共 "))
    add_field(rp, "NUMPAGES")
    style_run(rp.add_run(" 页"))
    for cell in table.rows[0].cells:
        tcPr = cell._tc.get_or_add_tcPr()
        tcBorders = OxmlElement("w:tcBorders")
        for edge in ("top", "left", "bottom", "right"):
            el = OxmlElement(f"w:{edge}")
            el.set(qn("w:val"), "none")
            tcBorders.append(el)
        tcPr.append(tcBorders)
    header._element.remove(hp0._element)

    for idx, line in enumerate(lines):
        p = doc.add_paragraph()
        p.paragraph_format.keep_with_next = False
        run = p.add_run(line.replace("\t", "    "))
        run.font.name = "Consolas"
        run.font.size = Pt(8)
        run._element.rPr.rFonts.set(qn("w:eastAsia"), "宋体")
        if (idx + 1) % 50 == 0 and idx + 1 < len(lines):
            run.add_break(WD_BREAK.PAGE)

    doc.save(dest)


def main():
    lines = collect_lines()
    print(f"Total effective code lines: {len(lines)}")
    if len(lines) >= 3000:
        selected = lines[:1500] + lines[-1500:]
    else:
        selected = lines
    print(f"Selected lines for submission: {len(selected)} ({(len(selected)+49)//50} pages)")
    docx_path = OUT_DIR / "Laura_V1.0_源程序.docx"
    build_docx(selected, docx_path)
    print(f"Saved: {docx_path}")


if __name__ == "__main__":
    main()
