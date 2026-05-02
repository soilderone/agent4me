from abc import ABC, abstractmethod
from typing import Any

from utils.logger import get_logger

logger = get_logger(__name__)


class WorkflowStep(ABC):
    @property
    @abstractmethod
    def name(self) -> str:
        """Step display name"""

    @abstractmethod
    def execute(self, context: dict) -> dict:
        """
        Execute this step.
        context: shared state dict from previous steps.
        Returns: updated context dict (merged into main context).
        """

    def preview(self, context: dict) -> str:
        """Return a human-readable preview of the step result for interactive mode."""
        return ""

    def prompt_user(self, context: dict) -> str | None:
        """
        Interactive mode: ask user for input.
        Returns user response, or None to accept as-is.
        """
        preview = self.preview(context)
        if preview:
            print(f"\n{'=' * 50}")
            print(preview)
            print("=" * 50)
        response = input("\n按 Enter 确认，或输入 'r' 重新生成，或输入修改意见: ").strip()
        return response if response else None


class Workflow:
    def __init__(self, steps: list[WorkflowStep], interactive: bool = False):
        self._steps = steps
        self._interactive = interactive

    def run(self, initial_context: dict | None = None) -> dict:
        context: dict[str, Any] = dict(initial_context or {})

        for i, step in enumerate(self._steps):
            logger.info("Workflow step %d/%d: %s", i + 1, len(self._steps), step.name)
            print(f"\n>>> 步骤 {i + 1}/{len(self._steps)}: {step.name}")

            while True:
                result = step.execute(context)
                context.update(result)

                if not self._interactive:
                    break

                user_input = step.prompt_user(context)
                if user_input is None:
                    break
                if user_input.lower() in ("r", "重试", "重新生成", "换一批"):
                    logger.info("User requested regeneration for step: %s", step.name)
                    print("[重新生成中...]")
                    continue
                context["user_feedback"] = user_input
                break

        return context
