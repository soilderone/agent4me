import json

from llm.client import LLMClient, LLMError
from utils.logger import get_logger
from workflows.base import WorkflowStep

logger = get_logger(__name__)

_SYSTEM_PROMPT = """\
你是一位经验丰富的家常菜营养师兼美食博主。你需要根据用户的偏好和场景，生成当日的菜单方案。

## 规则

1. 每套菜单包含 2-3 道菜（至少一荤一素，可含汤/凉菜）
2. 优先使用当季食材，控制在家常难度
3. 考虑营养均衡、色彩搭配、口感层次
4. 生成 2-3 套不同风格的方案供选择

## 输出格式（严格 JSON）

```json
{
  "menus": [
    {
      "name": "方案名（如：温馨两人食）",
      "summary": "一句话推荐理由",
      "dishes": [
        {
          "name": "菜名",
          "type": "荤菜|素菜|汤|凉菜|主食",
          "ingredients": ["食材1", "食材2"],
          "description": "一句话描述做法和口味特点",
          "cooking_time": "预计烹饪时间"
        }
      ],
      "total_time": "预计总用时",
      "difficulty": "简单|中等|较难"
    }
  ]
}
```

只输出 JSON，不要添加任何解释或 markdown 包裹。\
"""

_RECOVER_PROMPT = """\
上一轮生成的菜单用户不太满意，反馈如下：
{feedback}

请根据反馈重新生成菜单方案，保持 JSON 格式不变。\
"""


class MenuStep(WorkflowStep):
    def __init__(self, llm: LLMClient):
        self._llm = llm

    @property
    def name(self) -> str:
        return "菜单生成"

    def execute(self, context: dict) -> dict:
        preferences = context.get("preferences", "无特殊要求")
        feedback = context.get("user_feedback")

        user_prompt = f"用户偏好：{preferences}" if not feedback else _RECOVER_PROMPT.format(feedback=feedback)

        try:
            response = self._llm.chat(
                messages=[
                    {"role": "system", "content": _SYSTEM_PROMPT},
                    {"role": "user", "content": user_prompt},
                ],
                tools=None,
            )
            content = (response.content or "").strip()
            menus = self._parse_menus(content)

            if not menus:
                return {"menus": [], "selected_menu": None, "menu_error": "菜单生成失败，请重试"}

            context["menus"] = menus
            context["selected_menu"] = menus[0]
            context["menu_error"] = None
            return {
                "menus": menus,
                "selected_menu": menus[0],
                "menu_error": None,
            }
        except LLMError as e:
            logger.error("Menu generation failed: %s", e)
            return {"menus": [], "selected_menu": None, "menu_error": str(e)}

    def preview(self, context: dict) -> str:
        menus = context.get("menus", [])
        if not menus:
            return "(无菜单数据)"

        lines = []
        for i, menu in enumerate(menus):
            marker = " <-- 已选" if menu == context.get("selected_menu") else ""
            lines.append(f"方案 {i + 1}{marker}: {menu['name']} — {menu.get('summary', '')}")
            for dish in menu.get("dishes", []):
                lines.append(f"  · {dish['name']}（{dish.get('type', '')}）— {dish.get('description', '')}")
            lines.append(f"  总用时: {menu.get('total_time', '未知')} | 难度: {menu.get('difficulty', '未知')}")
            lines.append("")
        lines.append("输入方案编号（1-3）选择，或 'r' 重新生成")
        return "\n".join(lines)

    def prompt_user(self, context: dict) -> str | None:
        preview = self.preview(context)
        if preview:
            print(f"\n{'=' * 50}")
            print(preview)
            print("=" * 50)
        response = input("\n请选择方案编号（1-3），'r' 重新生成，或 Enter 确认默认: ").strip()

        if not response:
            return None
        if response.lower() in ("r", "重试", "重新生成", "换一批"):
            return response

        menus = context.get("menus", [])
        try:
            idx = int(response) - 1
            if 0 <= idx < len(menus):
                context["selected_menu"] = menus[idx]
                return None
        except ValueError:
            pass

        return response

    @staticmethod
    def _parse_menus(content: str) -> list[dict]:
        text = content
        if text.startswith("```"):
            lines = text.splitlines()
            lines = [line for line in lines if not line.startswith("```")]
            text = "\n".join(lines).strip()

        try:
            data = json.loads(text)
        except json.JSONDecodeError:
            logger.warning("Failed to parse menu JSON: %s...", text[:200])
            return []

        menus = data.get("menus", [])
        if not isinstance(menus, list) or not menus:
            return []

        return menus
