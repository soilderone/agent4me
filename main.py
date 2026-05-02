import argparse
import sys

from config import load_config
from core.agent import Agent
from llm.client import LLMClient
from llm.image_client import ImageClient
from memory.conversation import ConversationMemory
from memory.storage import LongTermStorage
from tools.calculator import Calculator
from tools.http_request import HttpRequest
from tools.pdf_translator import PDFTranslator
from tools.registry import ToolRegistry
from tools.search import Search
from utils.logger import setup_logging
from workflows.xiaohongshu import XiaohongshuWorkflow


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="ReAct AI Agent")
    parser.add_argument("--verbose", "-v", action="store_true", help="显示详细日志")
    parser.add_argument("--debug", "-d", action="store_true", help="显示调试日志（包含所有细节）")
    return parser.parse_args()


def main() -> None:
    args = parse_args()

    try:
        config = load_config()
    except ValueError as e:
        print(f"配置错误：{e}")
        sys.exit(1)

    if args.verbose:
        config.verbose = True
    if args.debug:
        config.debug = True

    setup_logging(verbose=config.verbose, debug=config.debug)

    llm = LLMClient(config)
    image_client = ImageClient(config)
    memory = ConversationMemory(config.max_context_messages)
    storage = LongTermStorage(config.long_term_memory_path, config.long_term_memory_capacity)

    registry = ToolRegistry(default_timeout=config.tool_timeout)
    registry.register(Calculator())
    registry.register(Search())
    registry.register(HttpRequest())
    registry.register(PDFTranslator(llm, config))

    agent = Agent(config, llm, memory, storage, registry)

    print(f"Agent 已启动 | 模型：{config.model}")
    print("命令：'exit' 退出 | 'clear' 清除对话 | 'memory' 查看记忆 | 'stats' 查看统计")
    print("      'xhs' 小红书内容工作流 | 'xhs auto' 全自动模式")
    print("-" * 60)

    while True:
        try:
            user_input = input("You: ").strip()
        except (EOFError, KeyboardInterrupt):
            print("\n再见！")
            break

        if not user_input:
            continue

        cmd = user_input.lower().strip()

        if cmd in ("exit", "quit", "q"):
            _print_stats(agent)
            print("再见！")
            break

        if cmd == "clear":
            memory.clear()
            print("[对话历史已清除]")
            continue

        if cmd == "memory":
            _print_memory(storage)
            continue

        if cmd == "stats":
            _print_stats(agent)
            continue

        if cmd == "xhs" or cmd == "xhs auto":
            _run_xhs_workflow(config, llm, image_client, interactive=(cmd == "xhs"))
            continue

        try:
            answer = agent.run(user_input)
            print(f"Agent: {answer}\n")
        except KeyboardInterrupt:
            print("\n[中断]")
        except Exception as e:
            print(f"[错误] {e}\n")


def _run_xhs_workflow(config, llm: LLMClient, image_client: ImageClient, interactive: bool) -> None:
    mode = "交互" if interactive else "全自动"
    print(f"\n{'=' * 60}")
    print(f"  小红书「今天吃什么」内容工作流  [{mode}模式]")
    print(f"{'=' * 60}")

    try:
        preferences = input("\n请描述你的需求（如：2人份、不吃辣、清淡家常菜）: ").strip()
    except (EOFError, KeyboardInterrupt):
        print("\n[已取消]")
        return

    if not preferences:
        preferences = "2人份家常菜，无特殊忌口"

    print(f"\n偏好：{preferences}")
    print("-" * 40)

    try:
        workflow = XiaohongshuWorkflow(
            config=config,
            llm=llm,
            image_client=image_client,
            interactive=interactive,
        )
        result = workflow.run(preferences)

        print(f"\n{'=' * 60}")
        print("  生成完成!")
        print(f"{'=' * 60}")

        if result.get("image_path"):
            print(f"  配图: {result['image_path']}")
        if result.get("content_md"):
            print(f"  文案: {result['content_md']}")
        if result.get("metadata"):
            print(f"  元数据: {result['metadata']}")

        if result.get("has_errors"):
            print("\n  注意：部分步骤生成了错误，请检查 metadata.json 中的 errors 字段")

        print(f"\n  输出目录: {result.get('output_dir', '未知')}")
        print()

    except KeyboardInterrupt:
        print("\n[工作流已中断]")
    except Exception as e:
        print(f"\n[工作流错误] {e}")


def _print_memory(storage: LongTermStorage) -> None:
    facts = storage.list_all()
    if facts:
        print(f"[长期记忆] 共 {len(facts)} 条：")
        for k, v in facts.items():
            print(f"  {k}: {v}")
    else:
        print("[长期记忆为空]")


def _print_stats(agent: Agent) -> None:
    usage = agent.get_token_usage()
    print(
        f"[统计] Token 用量 - "
        f"prompt: {usage['prompt_tokens']}, "
        f"completion: {usage['completion_tokens']}, "
        f"total: {usage['total_tokens']}"
    )


if __name__ == "__main__":
    main()
