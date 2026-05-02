import json
import os
from datetime import datetime

from config import Config
from llm.client import LLMClient
from llm.image_client import ImageClient
from utils.logger import get_logger
from workflows.base import Workflow
from workflows.copywriter import CopywriterStep
from workflows.image import ImageStep
from workflows.menu import MenuStep

logger = get_logger(__name__)


class XiaohongshuWorkflow:
    def __init__(
        self,
        config: Config,
        llm: LLMClient,
        image_client: ImageClient,
        interactive: bool = False,
    ):
        self._config = config
        self._llm = llm
        self._image_client = image_client
        self._interactive = interactive

    def run(self, preferences: str) -> dict:
        output_dir = self._prepare_output_dir(preferences)
        logger.info("XHS workflow started, output: %s, interactive: %s", output_dir, self._interactive)

        initial_context = {
            "preferences": preferences,
            "output_dir": output_dir,
        }

        steps = [
            MenuStep(self._llm),
            ImageStep(self._image_client),
            CopywriterStep(self._llm),
        ]

        workflow = Workflow(steps=steps, interactive=self._interactive)
        context = workflow.run(initial_context)

        result = self._save_output(context, output_dir)
        logger.info("XHS workflow completed: %s", output_dir)
        return result

    def _prepare_output_dir(self, preferences: str) -> str:
        base_dir = self._config.xhs_output_dir
        now = datetime.now()
        date_str = now.strftime("%Y-%m-%d")
        slug = preferences[:20].replace(" ", "_").replace("/", "_")
        folder_name = f"{date_str}_{slug}_{now.strftime('%H%M%S')}"
        output_dir = os.path.join(base_dir, folder_name)
        os.makedirs(output_dir, exist_ok=True)
        return output_dir

    def _save_output(self, context: dict, output_dir: str) -> dict:
        menu = context.get("selected_menu", {})
        image_path = context.get("image_path")
        copy = context.get("copy") or {}
        image_error = context.get("image_error")
        menu_error = context.get("menu_error")
        copy_error = context.get("copy_error")

        content_md = self._build_markdown(menu, copy, image_path)
        md_path = os.path.join(output_dir, "content.md")
        with open(md_path, "w", encoding="utf-8") as f:
            f.write(content_md)
        logger.info("Saved content.md to %s", md_path)

        metadata = {
            "preferences": context.get("preferences", ""),
            "created_at": datetime.now().isoformat(),
            "menu": menu,
            "image": {
                "path": image_path,
                "prompt": context.get("image_prompt", ""),
                "revised_prompt": context.get("image_revised_prompt", ""),
                "error": image_error,
            },
            "copy": copy,
            "errors": {
                "menu": menu_error,
                "image": image_error,
                "copy": copy_error,
            },
            "token_usage": {
                "prompt_tokens": self._llm.total_usage.prompt_tokens,
                "completion_tokens": self._llm.total_usage.completion_tokens,
                "total_tokens": self._llm.total_usage.total_tokens,
            },
        }
        meta_path = os.path.join(output_dir, "metadata.json")
        with open(meta_path, "w", encoding="utf-8") as f:
            json.dump(metadata, f, ensure_ascii=False, indent=2)
        logger.info("Saved metadata.json to %s", meta_path)

        return {
            "output_dir": output_dir,
            "content_md": md_path,
            "image_path": image_path,
            "metadata": meta_path,
            "has_errors": any([menu_error, image_error, copy_error]),
        }

    @staticmethod
    def _build_markdown(menu: dict, copy: dict, image_path: str | None) -> str:
        sections = []

        title = copy.get("selected_title") or (copy.get("titles") or [""])[0]
        if title:
            sections.append(f"# {title}\n")

        if image_path:
            sections.append("![配图](./image.png)\n")

        body = copy.get("body", "")
        if body:
            sections.append(body)
            sections.append("")

        interaction = copy.get("interaction", "")
        if interaction:
            sections.append(f"---\n\n**互动提问**: {interaction}\n")

        hashtags = copy.get("hashtags", [])
        if hashtags:
            sections.append("\n" + " ".join(hashtags))

        dishes = menu.get("dishes", [])
        if dishes:
            sections.append("\n---\n\n## 菜单详情\n")
            menu_name = menu.get("name", "")
            if menu_name:
                sections.append(f"**{menu_name}** ({menu.get('summary', '')})\n")
            for d in dishes:
                name = d.get("name", "")
                dtype = d.get("type", "")
                desc = d.get("description", "")
                ingredients = ", ".join(d.get("ingredients", []))
                sections.append(f"- **{name}**（{dtype}）— {desc}")
                if ingredients:
                    sections.append(f"  食材: {ingredients}")

        return "\n".join(sections)
