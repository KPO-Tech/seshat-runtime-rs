"""Starts the engine from its folder, whatever the working directory and without installing it:
`python serve.py --home <folder> [--privacy shape|rows]`. The host's MCP settings name this file, so they hold no secret and no path
to a package."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from analytics_engine.server import main  # noqa: E402

main()
