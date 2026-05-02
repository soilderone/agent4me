import json
import os
from collections import OrderedDict

from utils.logger import get_logger

logger = get_logger(__name__)


class LongTermStorage:
    """
    长期记忆，以 JSON 文件持久化 key-value 事实。
    支持 LRU 淘汰策略和容量限制。
    """

    def __init__(self, filepath: str = "memory_store.json", capacity: int = 1000):
        self._path = filepath
        self._capacity = max(capacity, 1)
        self._data: OrderedDict[str, str] = OrderedDict(self._load())
        self._evict_if_needed()

    def save_fact(self, key: str, value: str) -> None:
        if key in self._data:
            del self._data[key]
        self._data[key] = value
        self._evict_if_needed()
        self._save()
        logger.debug("Saved fact: %s (%d chars)", key, len(value))

    def recall(self, key: str) -> str | None:
        if key in self._data:
            self._data.move_to_end(key)
            return self._data[key]
        return None

    def search(self, query: str) -> list[tuple[str, str]]:
        query_lower = query.lower()
        results = []
        for k, v in self._data.items():
            if query_lower in k.lower() or query_lower in v.lower():
                results.append((k, v))
        results.sort(key=lambda x: len(x[1]))
        return results

    def list_all(self) -> dict:
        return dict(self._data)

    def delete(self, key: str) -> bool:
        if key in self._data:
            del self._data[key]
            self._save()
            logger.debug("Deleted fact: %s", key)
            return True
        return False

    def size(self) -> int:
        return len(self._data)

    def _evict_if_needed(self) -> None:
        evicted = 0
        while len(self._data) > self._capacity:
            oldest_key, _ = self._data.popitem(last=False)
            evicted += 1
        if evicted:
            logger.info("Evicted %d oldest memories (capacity=%d)", evicted, self._capacity)

    def _load(self) -> dict:
        if os.path.exists(self._path):
            try:
                with open(self._path, "r", encoding="utf-8") as f:
                    raw = f.read().strip()
                    if not raw:
                        return {}
                    data = json.loads(raw)
                    if isinstance(data, dict):
                        return data
                    logger.warning("Memory file %s has unexpected format, resetting", self._path)
                    return {}
            except json.JSONDecodeError as e:
                logger.warning("Memory file %s corrupt: %s, resetting", self._path, e)
                return {}
            except IOError as e:
                logger.warning("Cannot read memory file %s: %s", self._path, e)
                return {}
        return {}

    def _save(self) -> None:
        try:
            with open(self._path, "w", encoding="utf-8") as f:
                json.dump(dict(self._data), f, ensure_ascii=False, indent=2)
        except IOError as e:
            logger.error("Cannot save memory to %s: %s", self._path, e)
