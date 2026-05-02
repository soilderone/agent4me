import base64
import json
import random
import time
from dataclasses import dataclass

import requests

from config import Config
from utils.logger import get_logger

logger = get_logger(__name__)


@dataclass
class ImageResult:
    file_path: str
    revised_prompt: str = ""


class ImageClientError(Exception):
    pass


class ImageClient:
    def __init__(self, config: Config):
        self._config = config
        base_url = config.image_api_base_url or config.api_base_url
        self._url = f"{base_url}/images/generations"
        api_key = config.image_api_key or config.api_key
        self._headers = {
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
        }

    def generate(self, prompt: str, output_path: str, n: int = 1) -> ImageResult:
        payload = {
            "model": self._config.image_model,
            "prompt": prompt,
            "n": n,
            "size": self._config.image_size,
            "response_format": "b64_json",
        }

        max_attempts = self._config.max_retries + 1
        last_error: Exception | None = None

        for attempt in range(max_attempts):
            try:
                response = requests.post(
                    self._url,
                    headers=self._headers,
                    json=payload,
                    timeout=(15, self._config.timeout * 2),
                )

                if response.status_code == 429:
                    wait = self._backoff_time(attempt, response)
                    logger.warning("Image API rate limited, retry %.1fs (%d/%d)", wait, attempt + 1, max_attempts)
                    time.sleep(wait)
                    continue

                if response.status_code >= 500:
                    wait = self._backoff_time(attempt)
                    logger.warning("Image API %d, retry %.1fs", response.status_code, wait)
                    time.sleep(wait)
                    continue

                response.raise_for_status()
                return self._parse_and_save(response.json(), output_path)

            except requests.exceptions.Timeout as e:
                last_error = e
                wait = self._backoff_time(attempt)
                logger.warning("Image API timeout, retry %.1fs", wait)
                time.sleep(wait)

            except requests.exceptions.ConnectionError as e:
                last_error = e
                wait = self._backoff_time(attempt)
                logger.warning("Image API connection error, retry %.1fs", wait)
                time.sleep(wait)

            except requests.exceptions.HTTPError as e:
                raise ImageClientError(f"Image API HTTP {response.status_code}: {response.text[:500]}") from e

            except (json.JSONDecodeError, KeyError, IndexError) as e:
                raise ImageClientError(f"Image API response parse error: {e}") from e

        raise ImageClientError(f"Image generation failed after {self._config.max_retries} retries: {last_error}")

    def _backoff_time(self, attempt: int, response: requests.Response | None = None) -> float:
        if response is not None:
            retry_after = response.headers.get("Retry-After")
            if retry_after:
                try:
                    return float(retry_after)
                except ValueError:
                    pass
        return min(2 ** attempt + random.uniform(0, 1), 60)

    def _parse_and_save(self, data: dict, output_path: str) -> ImageResult:
        images = data.get("data")
        if not images or not isinstance(images, list):
            raise ImageClientError("Image API response missing 'data' array")

        first = images[0]
        revised_prompt = first.get("revised_prompt", "")

        b64 = first.get("b64_json")
        if b64:
            image_bytes = base64.b64decode(b64)
            with open(output_path, "wb") as f:
                f.write(image_bytes)
            logger.info("Image saved (b64): %s (%d bytes)", output_path, len(image_bytes))
            return ImageResult(file_path=output_path, revised_prompt=revised_prompt)

        url = first.get("url")
        if url:
            img_resp = requests.get(url, timeout=60)
            img_resp.raise_for_status()
            with open(output_path, "wb") as f:
                f.write(img_resp.content)
            logger.info("Image saved (url): %s (%d bytes)", output_path, len(img_resp.content))
            return ImageResult(file_path=output_path, revised_prompt=revised_prompt)

        raise ImageClientError("Image response contains neither b64_json nor url")
