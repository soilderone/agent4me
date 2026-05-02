import json

from llm.client import LLMClient, LLMError
from utils.logger import get_logger
from workflows.base import WorkflowStep

logger = get_logger(__name__)

_COPYWRITER_SYSTEM_PROMPT = """\
你是小红书平台上的美食领域头部博主，粉丝量 50 万+。你的文风亲切自然，像在跟闺蜜分享日常。

## 你的写作风格

1. **标题**：15-25 字，含 1-2 个 emoji，制造好奇心或共鸣
2. **正文**：300-500 字，口语化，多用短句和换行，适当用 emoji 点缀
3. **互动**：结尾必须有 1 个具体的互动提问
4. **标签**：5-8 个相关话题标签

## 输出格式（严格 JSON）

```json
{
  "titles": ["标题1", "标题2", "标题3"],
  "selected_title": "标题1",
  "body": "正文内容...",
  "interaction": "互动提问内容",
  "hashtags": ["#标签1", "#标签2", "#标签3", "#标签4", "#标签5"]
}
```

只输出 JSON，不要添加任何解释或 markdown 包裹。\
"""

_BODY_PROMPT_TEMPLATE = """\
请根据以下信息生成小红书笔记：

## 菜单信息
菜单名：{menu_name}
推荐语：{summary}
菜品：
{dishes_text}

## 图片描述
{image_desc}

## 用户偏好
{preferences}

## 写作要求
- 开头从"今天吃什么"的纠结切入，引发共鸣
- 中间自然引出这套菜单，简单分享做法亮点
- 语气轻松，像发朋友圈一样
- 适当使用 emoji 但不要过度（全文 8-12 个）
- 正文末尾加互动提问
- 生成 3 个备选标题\
"""


class CopywriterStep(WorkflowStep):
    def __init__(self, llm: LLMClient):
        self._llm = llm

    @property
    def name(self) -> str:
        return "文案生成"

    def execute(self, context: dict) -> dict:
        menu = context.get("selected_menu", {})
        image_desc = context.get("image_revised_prompt") or context.get("image_prompt", "家常菜美食照片")
        preferences = context.get("preferences", "无特殊要求")

        user_prompt = _BODY_PROMPT_TEMPLATE.format(
            menu_name=menu.get("name", "今日菜单"),
            summary=menu.get("summary", ""),
            dishes_text=self._format_dishes(menu.get("dishes", [])),
            image_desc=image_desc,
            preferences=preferences,
        )

        try:
            response = self._llm.chat(
                messages=[
                    {"role": "system", "content": _COPYWRITER_SYSTEM_PROMPT},
                    {"role": "user", "content": user_prompt},
                ],
                tools=None,
            )
            content = (response.content or "").strip()
            copy = self._parse_copy(content)

            if not copy:
                return {"copy": None, "copy_error": "文案解析失败"}

            return {"copy": copy, "copy_error": None}

        except LLMError as e:
            logger.error("Copy generation failed: %s", e)
            return {"copy": None, "copy_error": str(e)}

    def preview(self, context: dict) -> str:
        copy = context.get("copy")
        if not copy:
            error = context.get("copy_error", "未知错误")
            return f"文案生成失败: {error}"

        titles = copy.get("titles", [])
        selected = copy.get("selected_title", titles[0] if titles else "")
        body = copy.get("body", "")
        interaction = copy.get("interaction", "")
        hashtags = copy.get("hashtags", [])

        lines = []
        if titles:
            lines.append("备选标题:")
            for i, t in enumerate(titles):
                marker = " <-- " if t == selected else ""
                lines.append(f"  {i + 1}. {t}{marker}")
        lines.append("")
        lines.append(f"正文:\n{body}")
        if interaction:
            lines.append(f"\n互动提问: {interaction}")
        if hashtags:
            lines.append(f"\n标签: {' '.join(hashtags)}")
        lines.append("\n输入标题编号（1-3）选择，或 'r' 重新生成")

        return "\n".join(lines)

    def prompt_user(self, context: dict) -> str | None:
        preview = self.preview(context)
        if preview:
            print(f"\n{'=' * 50}")
            print(preview)
            print("=" * 50)

        response = input("\n输入标题编号（1-3），'r' 重新生成，或 Enter 确认: ").strip()

        if not response:
            return None
        if response.lower() in ("r", "重试", "重新生成"):
            return response

        copy = context.get("copy", {})
        titles = copy.get("titles", [])
        try:
            idx = int(response) - 1
            if 0 <= idx < len(titles):
                copy["selected_title"] = titles[idx]
                return None
        except ValueError:
            pass

        return response

    @staticmethod
    def _format_dishes(dishes: list[dict]) -> str:
        if not dishes:
            return "（无菜品信息）"
        lines = []
        for d in dishes:
            name = d.get("name", "")
            dtype = d.get("type", "")
            desc = d.get("description", "")
            time_ = d.get("cooking_time", "")
            lines.append(f"- {name}（{dtype}）{desc} [{time_}]")
        return "\n".join(lines)

    @staticmethod
    def _parse_copy(content: str) -> dict | None:
        text = content
        if text.startswith("```"):
            lines = text.splitlines()
            lines = [line for line in lines if not line.startswith("```")]
            text = "\n".join(lines).strip()

        try:
            data = json.loads(text)
        except json.JSONDecodeError:
            logger.warning("Failed to parse copy JSON: %s...", content[:200])
            return None

        if "body" not in data:
            return None

        titles = data.get("titles", [])
        if titles and not data.get("selected_title"):
            data["selected_title"] = titles[0]

        return data
