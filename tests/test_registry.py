import pytest

from tools.calculator import Calculator
from tools.registry import ToolRegistry


class TestToolRegistry:
    def test_register_and_get(self):
        reg = ToolRegistry()
        calc = Calculator()
        reg.register(calc)
        assert reg.get("calculator") is calc

    def test_duplicate_register(self):
        reg = ToolRegistry()
        reg.register(Calculator())
        with pytest.raises(ValueError, match="already registered"):
            reg.register(Calculator())

    def test_get_unknown(self):
        reg = ToolRegistry()
        with pytest.raises(KeyError, match="not found"):
            reg.get("nonexistent")

    def test_list_schemas(self):
        reg = ToolRegistry()
        reg.register(Calculator())
        schemas = reg.list_schemas()
        assert len(schemas) == 1
        assert schemas[0]["type"] == "function"
        assert schemas[0]["function"]["name"] == "calculator"
        assert "parameters" in schemas[0]["function"]

    def test_execute_success(self):
        reg = ToolRegistry()
        reg.register(Calculator())
        result = reg.execute("calculator", {"expression": "2 + 3"})
        assert result == "5"

    def test_execute_missing_required_args(self):
        reg = ToolRegistry()
        reg.register(Calculator())
        result = reg.execute("calculator", {})
        assert "参数校验失败" in result

    def test_execute_with_timeout(self):
        reg = ToolRegistry(default_timeout=5)
        reg.register(Calculator())
        result = reg.execute("calculator", {"expression": "1 + 1"})
        assert result == "2"

    def test_execute_invalid_tool(self):
        reg = ToolRegistry()
        with pytest.raises(KeyError):
            reg.execute("nonexistent", {})

    def test_execute_batch(self):
        reg = ToolRegistry()
        reg.register(Calculator())
        results = reg.execute_batch([
            ("calculator", {"expression": "1 + 1"}, "call_1"),
            ("calculator", {"expression": "2 * 3"}, "call_2"),
        ])
        assert len(results) == 2
        assert results[0].output == "2"
        assert results[1].output == "6"
        assert results[0].success is True
        assert results[1].success is True

    def test_execute_batch_empty(self):
        reg = ToolRegistry()
        assert reg.execute_batch([]) == []

    def test_execute_batch_with_invalid_args(self):
        reg = ToolRegistry()
        reg.register(Calculator())
        results = reg.execute_batch([
            ("calculator", {}, "call_1"),
        ])
        assert len(results) == 1
        assert results[0].success is False
        assert "参数校验失败" in results[0].output
