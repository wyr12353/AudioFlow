#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate docs/AudioFlow_支持设备列表.xlsx directly from device-db/*.json.

Single-source-of-truth exporter: reads the exact same JSON catalog compiled into
crates/audioflow-core/src/device_db.rs so the developer reference spreadsheet never drifts
from runtime code.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from typing import Any

from openpyxl import Workbook
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter

ROOT = Path(__file__).resolve().parent.parent
DEVICE_DB_DIR = ROOT / "device-db"
DEFAULT_OUT = ROOT / "docs" / "AudioFlow_支持设备列表.xlsx"

CATALOG_ORDER = [
    "walkplay.json",
    "fiio.json",
    "moondrop.json",
    "ktmicro_tanchjim.json",
    "shanling.json",
    "ibasso.json",
    "desktop_dac.json",
    "portable_and_bt.json",
]

CATEGORY_LABELS = {
    "usb_dongle": "便携 USB 小尾巴",
    "bt_dac_amp": "便携蓝牙解码耳放",
    "portable_dac_amp": "便携一体解码耳放",
    "bt_transmitter": "USB 蓝牙发射器",
    "desktop_dac_amp": "台式解码耳放 / DSP",
    "desktop_speaker": "桌面有源音箱",
    "dsp_cable": "USB-C DSP 音频线",
    "wired_dsp_iem": "有线 DSP 入耳耳机",
    "overear_headphone": "头戴式耳机",
    "tws_wireless": "真无线 / 颈挂耳机",
}

ART_KIND_LABELS = {
    "dongle": "便携耳放 (dongle)",
    "desktop": "台式机 (desktop)",
    "overear": "头戴耳机 (overear)",
    "iem": "入耳耳机 (iem)",
    "wireless": "无线耳机 (wireless)",
}

TRANSPORT_LABELS = {
    "usb_hid": "USB HID",
    "usb_midi": "USB-MIDI",
    "usb_serial": "USB 串口",
    "libusb_ep0": "内置 libusb0 (EP0)",
    "spp": "蓝牙 SPP",
    "ble": "蓝牙 BLE",
}

VERIFICATION_LABELS = {
    "hardware_verified": "已实机验证",
    "protocol_only": "协议适配",
    "unverified": "待验证",
}


def xl_color(css_hex: str) -> str:
    value = css_hex.removeprefix("#").upper()
    if len(value) != 6:
        raise ValueError(f"Expected #RRGGBB, got: {css_hex}")
    return "FF" + value


XL_HEAD_BG = xl_color("#F2F2F2")
XL_HEAD_INK = xl_color("#1A1A1A")
XL_INK = xl_color("#1A1A1A")
XL_MUTED = xl_color("#595959")
XL_LINE = xl_color("#D9D9D9")


def load_models() -> list[dict[str, Any]]:
    models: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    for filename in CATALOG_ORDER:
        path = DEVICE_DB_DIR / filename
        data = json.loads(path.read_text(encoding="utf-8"))
        if data.get("schema_version") != 1:
            raise ValueError(f"Unsupported schema_version in {path}")
        for model in data.get("models", []):
            mid = model["id"]
            if mid in seen_ids:
                raise ValueError(f"Duplicate model id: {mid}")
            seen_ids.add(mid)
            models.append(model)
    return models


def format_peq_bands(variants: list[dict[str, Any]]) -> int | str:
    bands = sorted({int(v.get("peq_bands") or 0) for v in variants})
    if not bands or bands == [0]:
        return "—"
    if len(bands) == 1:
        return bands[0]
    return " / ".join("—" if b == 0 else str(b) for b in bands)


def format_verification(variants: list[dict[str, Any]]) -> str:
    if not variants:
        return "—"
    order = {"hardware_verified": 0, "protocol_only": 1, "unverified": 2}
    best = min(
        (v.get("verification") or "unverified" for v in variants),
        key=lambda k: order.get(k, 99),
    )
    return VERIFICATION_LABELS.get(best, best)


def write_text_safe_cell(cell: Any, value: Any) -> None:
    """Write a cell value while preventing spreadsheet formula injection.

    openpyxl treats strings starting with '=' as formulas, and Excel/Calc can
    evaluate formula prefixes preceded by whitespace/control characters or when
    re-edited. Force string data type and quotePrefix on any risky leading text.
    """
    cell.value = value
    if isinstance(value, str) and value and (
        value[0] in ("=", "+", "-", "@", "\t", "\r", "\n")
        or value.lstrip(" \t\r\n").startswith(("=", "+", "-", "@"))
    ):
        cell.data_type = "s"
        cell.quotePrefix = True


def export_workbook(out_path: Path) -> tuple[int, int]:
    models = load_models()

    wb = Workbook()
    ws = wb.active
    ws.title = "支持设备"
    wb.properties.title = "AudioFlow 支持设备列表（由 device-db 自动生成）"

    columns = [
        ("型号 ID", 26, "left"),
        ("品牌", 15, "left"),
        ("型号", 28, "left"),
        ("设备分类", 19, "center"),
        ("矢量图形态", 18, "center"),
        ("连接方式", 20, "center"),
        ("PEQ段数", 11, "center"),
        ("驱动模块", 20, "center"),
        ("验证状态", 12, "center"),
    ]

    thin = Side(style="thin", color=XL_LINE)

    for c, (title, width, _align) in enumerate(columns, start=1):
        cell = ws.cell(row=1, column=c, value=title)
        cell.font = Font(name="微软雅黑", size=10.5, bold=True, color=XL_HEAD_INK)
        cell.fill = PatternFill("solid", fgColor=XL_HEAD_BG)
        cell.alignment = Alignment(horizontal="center", vertical="center")
        cell.border = Border(bottom=thin)
        ws.column_dimensions[get_column_letter(c)].width = width
    ws.row_dimensions[1].height = 26

    brands: set[str] = set()
    for row_idx, model in enumerate(models, start=2):
        brands.add(model["brand"])
        variants = model.get("variants", [])
        transports = " / ".join(
            dict.fromkeys(
                TRANSPORT_LABELS.get(v.get("transport", ""), v.get("transport", ""))
                for v in variants
                if v.get("transport")
            )
        ) or "—"
        drivers = " / ".join(
            dict.fromkeys(v["driver_id"] for v in variants if v.get("driver_id"))
        ) or "—"
        row_values = [
            model["id"],
            model["brand"],
            model["name"],
            CATEGORY_LABELS.get(model["category"], model["category"]),
            ART_KIND_LABELS.get(model["art_kind"], model["art_kind"]),
            transports,
            format_peq_bands(variants),
            drivers,
            format_verification(variants),
        ]
        for col_idx, (val, (_t, _w, align)) in enumerate(zip(row_values, columns), start=1):
            cell = ws.cell(row=row_idx, column=col_idx)
            write_text_safe_cell(cell, val)
            color = XL_MUTED if col_idx == 1 else XL_INK
            font_name = "Consolas" if col_idx in (1, 8) else "微软雅黑"
            cell.font = Font(name=font_name, size=10, color=color)
            cell.alignment = Alignment(horizontal=align, vertical="center")

    last_row = len(models) + 1
    last_col = get_column_letter(len(columns))
    ws.freeze_panes = "A2"
    ws.auto_filter.ref = f"A1:{last_col}{last_row}"

    ws.page_setup.orientation = "landscape"
    ws.page_setup.fitToWidth = 1
    ws.page_setup.fitToHeight = 0
    ws.sheet_properties.pageSetUpPr.fitToPage = True
    ws.print_title_rows = "1:1"

    out_path.parent.mkdir(parents=True, exist_ok=True)
    wb.save(out_path)
    return len(models), len(brands)


def main() -> None:
    parser = argparse.ArgumentParser(description="Export device-db/*.json to Excel reference table.")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT, help="Output .xlsx file path")
    args = parser.parse_args()

    count, brand_count = export_workbook(args.out)
    print(f"OK {args.out} ({count} models / {brand_count} brands)")


if __name__ == "__main__":
    main()
