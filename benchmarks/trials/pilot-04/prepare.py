"""Create one fresh participant workspace without hidden cases or solutions."""

import argparse
import subprocess
from pathlib import Path

from pilot import APPS, HERE, prior


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("task", choices=APPS)
    parser.add_argument(
        "workspace", type=Path, help="new directory outside the checkout"
    )
    parser.add_argument(
        "--kit", action="store_true", help="also install project instructions"
    )
    args = parser.parse_args()
    if args.workspace.exists():
        parser.error("workspace must not already exist")
    prior.prepare(args.workspace, APPS[args.task])
    tasks = HERE / "tasks"
    (args.workspace / "TASK.md").write_text(
        (tasks / f"{args.task}.md").read_text() + (tasks / "common.md").read_text()
    )
    if args.kit:
        subprocess.run(
            [prior.CLI, "agent", "init", args.workspace, "--write"], check=True
        )


if __name__ == "__main__":
    main()
