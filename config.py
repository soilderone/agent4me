import os
from dataclasses import dataclass


@dataclass
class Config:
    api_base_url: str = "https://api.openai.com/v1"
    api_key: str = ""
    model: str = "gpt-4o"
    max_react_steps: int = 10
    max_context_messages: int = 20
    long_term_memory_path: str = "memory_store.json"
    temperature: float = 0.7
    timeout: int = 60
    max_retries: int = 3
    tool_timeout: int = 30
    long_term_memory_capacity: int = 1000
    verbose: bool = False
    debug: bool = False
    image_api_base_url: str = ""
    image_api_key: str = ""
    image_model: str = "dall-e-3"
    image_size: str = "1024x1024"
    xhs_output_dir: str = "./xhs_output"


def load_config() -> Config:
    def _int(name: str, default: str) -> int:
        try:
            return int(os.environ.get(name, default))
        except ValueError:
            return int(default)

    def _float(name: str, default: str) -> float:
        try:
            return float(os.environ.get(name, default))
        except ValueError:
            return float(default)

    config = Config(
        api_base_url=os.environ.get("AGENT_API_BASE_URL", "https://api.openai.com/v1").rstrip("/"),
        api_key=os.environ.get("AGENT_API_KEY", ""),
        model=os.environ.get("AGENT_MODEL", "gpt-4o"),
        max_react_steps=_int("AGENT_MAX_REACT_STEPS", "10"),
        max_context_messages=_int("AGENT_MAX_CONTEXT_MESSAGES", "20"),
        long_term_memory_path=os.environ.get("AGENT_MEMORY_PATH", "memory_store.json"),
        temperature=_float("AGENT_TEMPERATURE", "0.7"),
        timeout=_int("AGENT_TIMEOUT", "60"),
        max_retries=_int("AGENT_MAX_RETRIES", "3"),
        tool_timeout=_int("AGENT_TOOL_TIMEOUT", "30"),
        long_term_memory_capacity=_int("AGENT_MEMORY_CAPACITY", "1000"),
        verbose=os.environ.get("AGENT_VERBOSE", "").lower() in ("1", "true", "yes"),
        debug=os.environ.get("AGENT_DEBUG", "").lower() in ("1", "true", "yes"),
        image_api_base_url=os.environ.get("AGENT_IMAGE_API_BASE_URL", "").rstrip("/"),
        image_api_key=os.environ.get("AGENT_IMAGE_API_KEY", ""),
        image_model=os.environ.get("AGENT_IMAGE_MODEL", "dall-e-3"),
        image_size=os.environ.get("AGENT_IMAGE_SIZE", "1024x1024"),
        xhs_output_dir=os.environ.get("AGENT_XHS_OUTPUT_DIR", "./xhs_output"),
    )

    errors = _validate(config)
    if errors:
        raise ValueError("配置校验失败:\n" + "\n".join(f"  - {e}" for e in errors))

    return config


def _validate(config: Config) -> list[str]:
    errors = []
    if not config.api_key:
        errors.append("AGENT_API_KEY 未设置")
    if not (0.0 <= config.temperature <= 2.0):
        errors.append(f"temperature 应在 [0, 2] 范围内，当前 {config.temperature}")
    if config.max_react_steps < 1:
        errors.append(f"max_react_steps 应 >= 1，当前 {config.max_react_steps}")
    if config.max_context_messages < 4:
        errors.append(f"max_context_messages 应 >= 4，当前 {config.max_context_messages}")
    if config.timeout < 5:
        errors.append(f"timeout 应 >= 5，当前 {config.timeout}")
    if config.max_retries < 0:
        errors.append(f"max_retries 应 >= 0，当前 {config.max_retries}")
    if config.image_size not in ("1024x1024", "1024x1792", "1792x1024", "512x512"):
        errors.append(f"image_size 不支持：{config.image_size}")
    return errors
