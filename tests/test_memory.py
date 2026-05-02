import os
import tempfile

from memory.conversation import ConversationMemory
from memory.storage import LongTermStorage


class TestConversationMemory:
    def test_add_and_get(self):
        mem = ConversationMemory(max_messages=10)
        mem.add("user", "hello")
        msgs = mem.get_messages()
        assert any(m["content"] == "hello" for m in msgs)

    def test_system_prompt(self):
        mem = ConversationMemory(max_messages=10)
        mem.set_system_prompt("You are a helper")
        mem.add("user", "hi")
        msgs = mem.get_messages()
        assert msgs[0]["role"] == "system"
        assert msgs[0]["content"] == "You are a helper"

    def test_system_prompt_update(self):
        mem = ConversationMemory(max_messages=10)
        mem.set_system_prompt("v1")
        mem.set_system_prompt("v2")
        msgs = mem.get_messages()
        assert len([m for m in msgs if m["role"] == "system"]) == 1
        assert msgs[0]["content"] == "v2"

    def test_trim_preserves_system(self):
        mem = ConversationMemory(max_messages=4)
        mem.set_system_prompt("sys")
        for i in range(10):
            mem.add("user", f"msg {i}")
        msgs = mem.get_messages()
        assert len(msgs) <= 4
        assert msgs[0]["role"] == "system"

    def test_clear(self):
        mem = ConversationMemory(max_messages=10)
        mem.set_system_prompt("sys")
        mem.add("user", "hello")
        mem.add("assistant", "hi")
        mem.clear()
        msgs = mem.get_messages()
        assert len(msgs) == 1
        assert msgs[0]["role"] == "system"

    def test_add_raw(self):
        mem = ConversationMemory(max_messages=10)
        raw = {"role": "assistant", "content": "raw msg", "tool_calls": []}
        mem.add_raw(raw)
        msgs = mem.get_messages()
        assert any(m["content"] == "raw msg" for m in msgs)

    def test_add_with_extra_fields(self):
        mem = ConversationMemory(max_messages=10)
        mem.add("tool", "result", tool_call_id="tc_123", name="calculator")
        msgs = mem.get_messages()
        tool_msg = [m for m in msgs if m["role"] == "tool"][0]
        assert tool_msg["tool_call_id"] == "tc_123"
        assert tool_msg["name"] == "calculator"

    def test_message_count(self):
        mem = ConversationMemory(max_messages=10)
        mem.set_system_prompt("sys")
        mem.add("user", "a")
        mem.add("assistant", "b")
        assert mem.message_count() == 3

    def test_summarizer_called(self):
        summarized = []

        def fake_summarizer(msgs):
            summarized.extend(msgs)
            return "summary text"

        mem = ConversationMemory(max_messages=8)
        mem.set_system_prompt("sys")
        mem.set_summarizer(fake_summarizer)
        for i in range(10):
            mem.add("user", f"msg {i}")
        assert len(summarized) > 0

    def test_summarizer_failure_fallback(self):
        def bad_summarizer(msgs):
            raise RuntimeError("boom")

        mem = ConversationMemory(max_messages=8)
        mem.set_system_prompt("sys")
        mem.set_summarizer(bad_summarizer)
        for i in range(10):
            mem.add("user", f"msg {i}")
        assert mem.message_count() <= 8


class TestLongTermStorage:
    def _make_storage(self, capacity: int = 100) -> tuple[LongTermStorage, str]:
        f = tempfile.NamedTemporaryFile(suffix=".json", delete=False)
        path = f.name
        f.close()
        return LongTermStorage(path, capacity), path

    def test_save_and_recall(self):
        storage, path = self._make_storage()
        try:
            storage.save_fact("name", "Alice")
            assert storage.recall("name") == "Alice"
        finally:
            os.unlink(path)

    def test_search(self):
        storage, path = self._make_storage()
        try:
            storage.save_fact("color", "blue")
            storage.save_fact("animal", "cat")
            storage.save_fact("food", "pizza")
            results = storage.search("cat")
            assert len(results) == 1
            assert results[0] == ("animal", "cat")
        finally:
            os.unlink(path)

    def test_search_case_insensitive(self):
        storage, path = self._make_storage()
        try:
            storage.save_fact("City", "Beijing")
            results = storage.search("beijing")
            assert len(results) == 1
        finally:
            os.unlink(path)

    def test_capacity_eviction(self):
        storage, path = self._make_storage(capacity=3)
        try:
            storage.save_fact("a", "1")
            storage.save_fact("b", "2")
            storage.save_fact("c", "3")
            storage.save_fact("d", "4")
            assert storage.recall("a") is None
            assert storage.recall("d") == "4"
            assert storage.size() == 3
        finally:
            os.unlink(path)

    def test_overwrite_moves_to_end(self):
        storage, path = self._make_storage(capacity=2)
        try:
            storage.save_fact("a", "1")
            storage.save_fact("b", "2")
            storage.save_fact("a", "updated")
            storage.save_fact("c", "3")
            assert storage.recall("a") == "updated"
            assert storage.recall("b") is None
            assert storage.recall("c") == "3"
        finally:
            os.unlink(path)

    def test_delete(self):
        storage, path = self._make_storage()
        try:
            storage.save_fact("key", "value")
            assert storage.delete("key") is True
            assert storage.recall("key") is None
            assert storage.delete("nonexistent") is False
        finally:
            os.unlink(path)

    def test_persistence(self):
        storage, path = self._make_storage()
        try:
            storage.save_fact("name", "Bob")
            storage2 = LongTermStorage(path)
            assert storage2.recall("name") == "Bob"
        finally:
            os.unlink(path)

    def test_list_all(self):
        storage, path = self._make_storage()
        try:
            storage.save_fact("k1", "v1")
            storage.save_fact("k2", "v2")
            all_data = storage.list_all()
            assert all_data == {"k1": "v1", "k2": "v2"}
        finally:
            os.unlink(path)

    def test_corrupt_file_recovery(self):
        f = tempfile.NamedTemporaryFile(suffix=".json", delete=False, mode="w")
        f.write("{invalid json")
        f.close()
        path = f.name
        try:
            storage = LongTermStorage(path)
            storage.save_fact("test", "works")
            assert storage.recall("test") == "works"
        finally:
            os.unlink(path)

    def test_empty_search(self):
        storage, path = self._make_storage()
        try:
            storage.save_fact("a", "apple")
            assert storage.search("xyz") == []
        finally:
            os.unlink(path)
