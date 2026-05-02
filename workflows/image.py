import os

from llm.image_client import ImageClient, ImageClientError
from utils.logger import get_logger
from workflows.base import WorkflowStep

logger = get_logger(__name__)

_IMAGE_PROMPT_TEMPLATE = """\
A warm and cozy Chinese home dining table, shot from above at a 45-degree angle.
{dish_descriptions}
Beautifully plated on white and celadon ceramic dishes arranged on a light wooden table.
Natural warm afternoon lighting from a nearby window, soft shadows.
Fresh steaming hot food, appetizing colors, garnished with green onions and sesame seeds.
Background: a clean modern Chinese home kitchen with soft bokeh.
Professional food photography style, shallow depth of field.
No text, no watermark, no people.\
"""

_FALLBACK_PROMPT = """\
A beautiful Chinese home-cooked meal spread on a warm wooden dining table.
Multiple dishes including stir-fries, soup, and rice in ceramic bowls.
Warm natural lighting, food photography style, shot from above.
Appetizing colors, steam rising from hot dishes.
Clean home kitchen background with soft bokeh.
No text, no watermarks, no people.\
"""


class ImageStep(WorkflowStep):
    def __init__(self, image_client: ImageClient):
        self._client = image_client

    @property
    def name(self) -> str:
        return "配图生成"

    def execute(self, context: dict) -> dict:
        menu = context.get("selected_menu")
        output_dir = context.get("output_dir", ".")

        prompt = self._build_prompt(menu)

        os.makedirs(output_dir, exist_ok=True)
        image_path = os.path.join(output_dir, "image.png")

        try:
            result = self._client.generate(prompt=prompt, output_path=image_path)
            logger.info("Image generated: %s", result.file_path)
            return {
                "image_path": result.file_path,
                "image_prompt": prompt,
                "image_revised_prompt": result.revised_prompt,
                "image_error": None,
            }
        except ImageClientError as e:
            logger.error("Image generation failed: %s", e)
            return {
                "image_path": None,
                "image_prompt": prompt,
                "image_revised_prompt": "",
                "image_error": str(e),
            }

    def preview(self, context: dict) -> str:
        image_path = context.get("image_path")
        error = context.get("image_error")

        if error:
            return f"图片生成失败: {error}"

        if image_path:
            revised = context.get("image_revised_prompt", "")
            lines = [
                f"图片已生成: {image_path}",
            ]
            if revised:
                lines.append(f"AI 调整后的 prompt: {revised[:200]}")
            return "\n".join(lines)

        return "(无图片数据)"

    @staticmethod
    def _build_prompt(menu: dict | None) -> str:
        if not menu:
            return _FALLBACK_PROMPT

        dishes = menu.get("dishes", [])
        if not dishes:
            return _FALLBACK_PROMPT

        descriptions = []
        for dish in dishes:
            name = dish.get("name", "")
            desc = dish.get("description", "")
            if name:
                descriptions.append(f"- {name}: {desc}")

        dish_text = "\n".join(descriptions)
        return _IMAGE_PROMPT_TEMPLATE.format(dish_descriptions=dish_text)
