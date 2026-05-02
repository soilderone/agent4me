import concurrent.futures
from dataclasses import dataclass

from tools.base import Tool
from utils.logger import get_logger

logger = get_logger(__name__)


@dataclass
class ToolResult:
    tool_name: str
    tool_call_id: str
    output: str
    success: bool


class ToolRegistry:
    def __init__(self, default_timeout: int = 30):
        self._tools: dict[str, Tool] = {}
        self._default_timeout = default_timeout

    def register(self, tool: Tool) -> None:
        if tool.name in self._tools:
            raise ValueError(f"Tool '{tool.name}' already registered")
        self._tools[tool.name] = tool
        logger.info("Registered tool: %s", tool.name)

    def get(self, name: str) -> Tool:
        if name not in self._tools:
            raise KeyError(
                f"Tool '{name}' not found. Available: {list(self._tools.keys())}"
            )
        return self._tools[name]

    def list_schemas(self) -> list[dict]:
        schemas = []
        for tool in self._tools.values():
            schemas.append({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                },
            })
        return schemas

    def execute(
        self,
        name: str,
        arguments: dict,
        timeout: int | None = None,
    ) -> str:
        tool = self.get(name)

        errors = tool.validate_args(arguments)
        if errors:
            msg = f"参数校验失败: {'; '.join(errors)}"
            logger.warning("Tool '%s': %s", name, msg)
            return msg

        actual_timeout = timeout or self._default_timeout
        logger.debug("Executing '%s' (timeout=%ds) args=%s", name, actual_timeout, arguments)

        try:
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as executor:
                future = executor.submit(tool.run, **arguments)
                result = future.result(timeout=actual_timeout)
                logger.debug("Tool '%s' completed", name)
                return result
        except concurrent.futures.TimeoutError:
            logger.warning("Tool '%s' timed out (%ds)", name, actual_timeout)
            return f"工具 '{name}' 执行超时（{actual_timeout}秒），请调整参数或稍后重试"
        except TypeError as e:
            logger.warning("Tool '%s' argument error: %s", name, e)
            return f"工具 '{name}' 参数错误：{e}"
        except Exception as e:
            logger.error("Tool '%s' failed: %s", name, e)
            return f"工具 '{name}' 执行出错：{e}"

    def execute_batch(
        self,
        calls: list[tuple[str, dict, str]],
        timeout: int | None = None,
    ) -> list[ToolResult]:
        """
        Execute multiple tool calls in parallel.
        calls: [(tool_name, arguments, tool_call_id), ...]
        Returns results in the same order as input.
        """
        if not calls:
            return []

        actual_timeout = timeout or self._default_timeout
        results: list[ToolResult | None] = [None] * len(calls)

        with concurrent.futures.ThreadPoolExecutor(max_workers=len(calls)) as executor:
            future_to_index: dict[concurrent.futures.Future, int] = {}

            for i, (name, args, call_id) in enumerate(calls):
                errors = self.get(name).validate_args(args)
                if errors:
                    results[i] = ToolResult(
                        tool_name=name,
                        tool_call_id=call_id,
                        output=f"参数校验失败: {'; '.join(errors)}",
                        success=False,
                    )
                    continue

                future = executor.submit(self.get(name).run, **args)
                future_to_index[future] = i

            try:
                for future in concurrent.futures.as_completed(
                    future_to_index, timeout=actual_timeout
                ):
                    idx = future_to_index[future]
                    tc_name, _, tc_id = calls[idx]
                    try:
                        output = future.result()
                        results[idx] = ToolResult(
                            tool_name=tc_name,
                            tool_call_id=tc_id,
                            output=output,
                            success=True,
                        )
                    except Exception as e:
                        results[idx] = ToolResult(
                            tool_name=tc_name,
                            tool_call_id=tc_id,
                            output=f"执行出错：{e}",
                            success=False,
                        )
            except TimeoutError:
                pass

        for i, r in enumerate(results):
            if r is None:
                results[i] = ToolResult(
                    tool_name=calls[i][0],
                    tool_call_id=calls[i][2],
                    output=f"执行超时（{actual_timeout}秒）",
                    success=False,
                )

        return results  # type: ignore[return-value]
