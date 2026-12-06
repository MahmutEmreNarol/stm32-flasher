#!/usr/bin/env python3
"""Add this copy of STM32 Flasher to the current user's application menu."""
import os
from pathlib import Path

app = Path(__file__).resolve().parent
binary = app / "bin" / "stm32-flasher-desktop"
if not binary.is_file() or not os.access(binary, os.X_OK):
    raise SystemExit("Uygulama bulunamadı: bin/stm32-flasher-desktop")

def exec_quote(path):
    value = str(path).replace("%", "%%")
    for char in ("\\", '"', "`", "$"):
        value = value.replace(char, "\\" + char)
    return '"' + value + '"'

entry = "\n".join([
    "[Desktop Entry]", "Type=Application", "Version=1.0",
    "Name=STM32 Flasher", "GenericName=STM32 Firmware Programmer",
    "Comment=STM32F407VG USB DFU programlayıcı",
    "Exec=" + exec_quote(binary),
    "Icon=" + str(app / "assets" / "io.stm32flasher.Desktop.svg"),
    "Terminal=false", "Categories=Development;Electronics;",
    "StartupNotify=true", "StartupWMClass=io.stm32flasher.Desktop", "",
])
data = Path(os.environ.get("XDG_DATA_HOME", str(Path.home() / ".local" / "share")))
destination = data / "applications" / "io.stm32flasher.Desktop.desktop"
destination.parent.mkdir(parents=True, exist_ok=True)
destination.write_text(entry, encoding="utf-8")
print("Uygulama menüsüne eklendi: STM32 Flasher")
print("Bu proje klasörünü taşırsanız install-user.py dosyasını yeniden çalıştırın.")
