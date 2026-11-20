"""Use ab-freeze's scorer without a second metric implementation."""

import importlib.util
from pathlib import Path
import sys

def load(ab_dir):
    path = Path(ab_dir) / "score.py"
    spec = importlib.util.spec_from_file_location("investigate_ab_score", path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    for name in ("load_run", "score"):
        if not callable(getattr(module, name, None)):
            raise ValueError(f"ab-freeze scorer lacks {name}")
    return module
