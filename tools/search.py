import os

from tools.base import Tool
from utils.logger import get_logger

logger = get_logger(__name__)


class Search(Tool):
    """
    搜索工具。支持通过环境变量配置真实搜索 API。
    设置 SEARCH_API_KEY 和 SEARCH_API_PROVIDER=tavily 以启用。
    """

    @property
    def name(self) -> str:
        return "search"

    @property
    def description(self) -> str:
        return "搜索互联网上的信息。当你需要查找最新资讯、事实数据或不确定的信息时使用。"

    @property
    def parameters(self) -> dict:
        return {
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "搜索关键词或自然语言问题",
                },
                "max_results": {
                    "type": "integer",
                    "description": "最大返回结果数，默认 3",
                },
            },
            "required": ["query"],
        }

    def run(self, query: str, max_results: int = 3) -> str:
        api_key = os.environ.get("SEARCH_API_KEY", "")
        api_provider = os.environ.get("SEARCH_API_PROVIDER", "stub").lower()

        if api_provider == "tavily" and api_key:
            return self._search_tavily(query, api_key, max_results)

        logger.info("Search stub called (no API configured): %s", query)
        return (
            f"[搜索桩] 查询词：'{query}'\n"
            "提示：当前 search 工具为示例桩，未接入真实搜索 API。\n"
            "请在环境变量中设置 SEARCH_API_KEY 和 SEARCH_API_PROVIDER=tavily 以启用搜索。\n"
            "支持的搜索服务：Tavily (https://tavily.com)"
        )

    def _search_tavily(self, query: str, api_key: str, max_results: int) -> str:
        try:
            import requests

            response = requests.post(
                "https://api.tavily.com/search",
                json={
                    "query": query,
                    "api_key": api_key,
                    "max_results": max_results,
                    "search_depth": "basic",
                },
                timeout=15,
            )
            response.raise_for_status()
            results = response.json().get("results", [])
            if not results:
                return f"未找到与 '{query}' 相关的搜索结果"

            lines = []
            for r in results:
                title = r.get("title", "")
                content = r.get("content", "")
                url = r.get("url", "")
                lines.append(f"- {title}\n  {content}\n  来源: {url}")
            return "\n\n".join(lines)
        except Exception as e:
            logger.error("Tavily search failed: %s", e)
            return f"搜索失败：{e}"
