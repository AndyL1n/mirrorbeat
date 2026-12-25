"""
訊息框一律以純文字顯示。

Qt 預設會自動判斷內容是不是 HTML，而訊息裡常有檔名、專案內容、影片標題這類外來文字。
像 <img src="//主機/x"> 這種內容，光是顯示就會讓 Windows 對外送出登入憑證。
"""
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QMessageBox as _Base


class QMessageBox(_Base):
    def __init__(self, *args):
        super().__init__(*args)
        self.setTextFormat(Qt.TextFormat.PlainText)

    @staticmethod
    def _show(icon, parent, title, text, buttons=None, default=None):
        box = QMessageBox(parent)
        box.setIcon(icon)
        box.setWindowTitle(title)
        box.setText(text)
        box.setStandardButtons(buttons or _Base.StandardButton.Ok)
        if default:
            box.setDefaultButton(default)
        return _Base.StandardButton(box.exec())

    @staticmethod
    def information(*a):
        return QMessageBox._show(_Base.Icon.Information, *a)

    @staticmethod
    def warning(*a):
        return QMessageBox._show(_Base.Icon.Warning, *a)

    @staticmethod
    def critical(*a):
        return QMessageBox._show(_Base.Icon.Critical, *a)

    @staticmethod
    def question(*a):
        return QMessageBox._show(_Base.Icon.Question, *a)
