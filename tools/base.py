from abc import ABC, abstractmethod


class Tool(ABC):
    @property
    @abstractmethod
    def name(self) -> str:
        """Tool unique identifier used by the LLM to invoke this tool"""

    @property
    @abstractmethod
    def description(self) -> str:
        """Tool description that helps the LLM decide when to use this tool"""

    @property
    @abstractmethod
    def parameters(self) -> dict:
        """JSON Schema defining the tool's parameters"""

    @abstractmethod
    def run(self, **kwargs) -> str:
        """Execute the tool and return a string result for the LLM to observe"""

    def validate_args(self, args: dict) -> list[str]:
        """Validate arguments against the parameter schema. Returns error messages."""
        schema = self.parameters
        required = schema.get("required", [])
        properties = schema.get("properties", {})
        errors = []

        for param in required:
            if param not in args or args[param] is None:
                errors.append(f"缺少必需参数: {param}")

        for key, value in args.items():
            if key in properties:
                expected_type = properties[key].get("type")
                if expected_type and not self._check_type(value, expected_type):
                    errors.append(f"参数 '{key}' 类型错误，期望 {expected_type}")

        return errors

    @staticmethod
    def _check_type(value, expected_type: str) -> bool:
        type_map = {
            "string": str,
            "integer": int,
            "number": (int, float),
            "boolean": bool,
            "object": dict,
            "array": list,
        }
        expected = type_map.get(expected_type)
        if expected is None:
            return True
        return isinstance(value, expected)
