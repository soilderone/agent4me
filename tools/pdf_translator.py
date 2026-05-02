import json
import os

import fitz

from config import Config
from llm.client import LLMClient
from tools.base import Tool
from utils.logger import get_logger

logger = get_logger(__name__)

_BATCH_MAX_CHARS = 3000
_MIN_FONT_SIZE = 4.0

_CJK_FONT_MAP = {
    "中文": "china-s", "chinese": "china-s", "简体中文": "china-s",
    "zh": "china-s", "zh-cn": "china-s",
    "繁体中文": "china-t", "zh-tw": "china-t", "traditional chinese": "china-t",
    "日语": "japan", "japanese": "japan", "ja": "japan", "日本語": "japan",
    "韩语": "korea", "korean": "korea", "ko": "korea", "한국어": "korea",
}


class PDFTranslator(Tool):
    def __init__(self, llm: LLMClient, config: Config):
        self._llm = llm
        self._config = config

    @property
    def name(self) -> str:
        return "pdf_translator"

    @property
    def description(self) -> str:
        return "翻译 PDF 文件为指定语言，保持原有排版格式，输出新的 PDF 文件。"

    @property
    def parameters(self) -> dict:
        return {
            "type": "object",
            "properties": {
                "file_path": {
                    "type": "string",
                    "description": "要翻译的 PDF 文件完整路径",
                },
                "target_language": {
                    "type": "string",
                    "description": "目标翻译语言，例如 '英语'、'中文'、'日语'、'法语'",
                },
                "output_path": {
                    "type": "string",
                    "description": "翻译后 PDF 的输出路径（可选，默认在原文件名后加 _translated）",
                },
            },
            "required": ["file_path", "target_language"],
        }

    def run(self, file_path: str, target_language: str, output_path: str | None = None) -> str:
        if not os.path.isfile(file_path):
            return f"文件不存在：{file_path}"
        if not file_path.lower().endswith(".pdf"):
            return "请提供 PDF 格式的文件"

        if not output_path:
            base, ext = os.path.splitext(file_path)
            output_path = f"{base}_translated{ext}"

        try:
            doc = fitz.open(file_path)
        except Exception as e:
            return f"无法打开 PDF：{e}"

        font_name = self._get_font_name(target_language)
        total_pages = len(doc)
        total_blocks = 0
        failed_pages = 0

        try:
            for page_num in range(total_pages):
                page = doc[page_num]
                try:
                    count = self._process_page(page, target_language, font_name)
                    total_blocks += count
                    logger.info("Page %d/%d: %d blocks translated", page_num + 1, total_pages, count)
                except Exception as e:
                    failed_pages += 1
                    logger.warning("Page %d failed: %s", page_num + 1, e)

            if total_blocks == 0:
                doc.close()
                return "PDF 中未找到可翻译的文本（可能是纯图片/扫描件）"

            doc.save(output_path, garbage=4, deflate=True)
            doc.close()

            msg = f"翻译完成！共处理 {total_pages} 页、{total_blocks} 个文本块。输出文件：{output_path}"
            if failed_pages:
                msg += f"\n注意：{failed_pages} 页翻译失败已跳过"
            return msg
        except Exception as e:
            doc.close()
            logger.error("Translation failed: %s", e)
            return f"翻译过程中出错：{e}"

    def _process_page(self, page, target_language: str, font_name: str) -> int:
        blocks = self._extract_text_blocks(page)
        if not blocks:
            return 0

        texts = [b["text"] for b in blocks]
        translated = self._translate_batch(texts, target_language)

        for block in blocks:
            rect = fitz.Rect(block["bbox"])
            page.add_redact_annot(rect, fill=(1, 1, 1))

        page.apply_redactions()

        for block, trans in zip(blocks, translated):
            rect = fitz.Rect(block["bbox"])
            self._insert_text_fit(
                page, rect, trans,
                font_size=block["font_size"],
                font_name=font_name,
                color=block["color_rgb"],
            )

        return len(blocks)

    def _extract_text_blocks(self, page) -> list[dict]:
        page_dict = page.get_text("dict", flags=fitz.TEXT_PRESERVE_WHITESPACE)
        blocks = []

        for block in page_dict.get("blocks", []):
            if block.get("type") != 0:
                continue

            lines_text: list[str] = []
            sizes: list[float] = []
            colors: list[int] = []

            for line in block.get("lines", []):
                spans_text: list[str] = []
                for span in line.get("spans", []):
                    text = span.get("text", "")
                    if text.strip():
                        spans_text.append(text)
                        sizes.append(span.get("size", 12.0))
                        colors.append(span.get("color", 0))
                if spans_text:
                    lines_text.append("".join(spans_text))

            full_text = "\n".join(lines_text).strip()
            if not full_text:
                continue

            font_size = max(set(sizes), key=sizes.count) if sizes else 12.0
            color_int = max(set(colors), key=colors.count) if colors else 0
            color_rgb = (
                ((color_int >> 16) & 0xFF) / 255.0,
                ((color_int >> 8) & 0xFF) / 255.0,
                (color_int & 0xFF) / 255.0,
            )

            blocks.append({
                "bbox": block["bbox"],
                "text": full_text,
                "font_size": font_size,
                "color_rgb": color_rgb,
            })

        return blocks

    def _translate_batch(self, texts: list[str], target_language: str) -> list[str]:
        if not texts:
            return []

        batches: list[list[int]] = []
        current: list[int] = []
        current_chars = 0

        for i, t in enumerate(texts):
            if current_chars + len(t) > _BATCH_MAX_CHARS and current:
                batches.append(current)
                current = []
                current_chars = 0
            current.append(i)
            current_chars += len(t)
        if current:
            batches.append(current)

        result = list(texts)
        for batch_idx, idx_batch in enumerate(batches):
            logger.debug("Translating batch %d/%d (%d texts)", batch_idx + 1, len(batches), len(idx_batch))
            batch_texts = [texts[i] for i in idx_batch]
            translated = self._call_llm_translate(batch_texts, target_language)
            for j, idx in enumerate(idx_batch):
                if j < len(translated):
                    result[idx] = translated[j]

        return result

    def _call_llm_translate(self, texts: list[str], target_language: str) -> list[str]:
        input_json = json.dumps({"texts": texts}, ensure_ascii=False)

        messages = [
            {
                "role": "system",
                "content": (
                    f"你是专业翻译。将输入 JSON 中 texts 数组的每段文本翻译为{target_language}。\n"
                    "规则：\n"
                    "1. 只返回 JSON：{\"texts\": [\"译文1\", \"译文2\", ...]}\n"
                    "2. 保持数组长度和顺序一致\n"
                    "3. 纯数字、公式、专有名词可保留原文\n"
                    "4. 不要输出任何解释文字或 markdown 包裹"
                ),
            },
            {"role": "user", "content": input_json},
        ]

        try:
            resp = self._llm.chat(messages, tools=None)
            content = (resp.content or "").strip()

            if content.startswith("```"):
                lines = content.splitlines()
                lines = [line for line in lines if not line.startswith("```")]
                content = "\n".join(lines).strip()

            parsed = json.loads(content)
            translated = parsed.get("texts", [])

            if len(translated) == len(texts):
                return translated

            logger.warning(
                "Translation count mismatch: expected %d, got %d", len(texts), len(translated)
            )
        except Exception as e:
            logger.warning("LLM translation failed: %s", e)

        return texts

    def _insert_text_fit(self, page, rect, text: str, font_size: float, font_name: str, color: tuple) -> None:
        size = font_size
        while size >= _MIN_FONT_SIZE:
            rc = page.insert_textbox(
                rect, text,
                fontsize=size,
                fontname=font_name,
                color=color,
                align=fitz.TEXT_ALIGN_LEFT,
            )
            if rc >= 0:
                return
            size -= 0.5

        page.insert_textbox(
            rect, text,
            fontsize=_MIN_FONT_SIZE,
            fontname=font_name,
            color=color,
            align=fitz.TEXT_ALIGN_LEFT,
        )

    @staticmethod
    def _get_font_name(target_language: str) -> str:
        lang = target_language.lower().strip()
        for keyword, font in _CJK_FONT_MAP.items():
            if keyword in lang or lang in keyword:
                return font
        return "helv"
