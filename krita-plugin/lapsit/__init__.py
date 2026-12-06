"""Lapsit 延时录制：把 Krita 的画布合成图发给 Lapsit 录制服务。"""

try:
    from krita import Krita, DockWidgetFactory, DockWidgetFactoryBase
except ImportError:  # 不在 Krita 里（测试时只导入 core）
    Krita = None

if Krita is not None:
    from .extension import LapsitExtension, LapsitDocker

    _app = Krita.instance()
    _app.addExtension(LapsitExtension(_app))
    _app.addDockWidgetFactory(DockWidgetFactory("lapsit_status", DockWidgetFactoryBase.DockRight, LapsitDocker))
