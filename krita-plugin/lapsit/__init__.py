# Lapsit Krita plugin entry

try:
    from krita import Krita, DockWidgetFactory, DockWidgetFactoryBase
except ImportError:
    Krita = None

if Krita is not None:
    from .extension import LapsitExtension, LapsitDocker

    _app = Krita.instance()
    _app.addExtension(LapsitExtension(_app))
    _app.addDockWidgetFactory(DockWidgetFactory("lapsit_status", DockWidgetFactoryBase.DockRight, LapsitDocker))
