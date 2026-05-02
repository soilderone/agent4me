import ipaddress
import json
import socket
from urllib.parse import urlparse

import requests

from tools.base import Tool

_MAX_RESPONSE_LENGTH = 2000

_BLOCKED_NETWORKS = [
    ipaddress.ip_network("127.0.0.0/8"),
    ipaddress.ip_network("10.0.0.0/8"),
    ipaddress.ip_network("172.16.0.0/12"),
    ipaddress.ip_network("192.168.0.0/16"),
    ipaddress.ip_network("169.254.0.0/16"),
    ipaddress.ip_network("::1/128"),
    ipaddress.ip_network("fc00::/7"),
    ipaddress.ip_network("fe80::/10"),
    ipaddress.ip_network("0.0.0.0/8"),
]

_BLOCKED_SCHEMES = {"file", "ftp", "data", "javascript", "gopher", "dict", "ldap"}


def _is_private_host(hostname: str) -> bool:
    try:
        addr_info = socket.getaddrinfo(hostname, None, socket.AF_UNSPEC, socket.SOCK_STREAM)
        for _, _, _, _, sockaddr in addr_info:
            ip = ipaddress.ip_address(sockaddr[0])
            for network in _BLOCKED_NETWORKS:
                if ip in network:
                    return True
    except socket.gaierror:
        return True
    return False


class HttpRequest(Tool):
    @property
    def name(self) -> str:
        return "http_request"

    @property
    def description(self) -> str:
        return "向指定 URL 发送 HTTP GET 或 POST 请求，返回响应内容。适合调用开放 API 或获取网页数据。"

    @property
    def parameters(self) -> dict:
        return {
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "请求的完整 URL，例如 'https://api.example.com/data'",
                },
                "method": {
                    "type": "string",
                    "enum": ["GET", "POST"],
                    "description": "HTTP 方法，默认 GET",
                },
                "body": {
                    "type": "object",
                    "description": "POST 请求的 JSON 请求体（可选）",
                },
                "headers": {
                    "type": "object",
                    "description": "额外的请求头（可选）",
                },
            },
            "required": ["url"],
        }

    def run(
        self,
        url: str,
        method: str = "GET",
        body: dict | None = None,
        headers: dict | None = None,
    ) -> str:
        parsed = urlparse(url)

        if parsed.scheme.lower() in _BLOCKED_SCHEMES or not parsed.scheme:
            return f"不允许的 URL 协议：{parsed.scheme or '(空)'}"

        if not parsed.hostname:
            return "无效的 URL：缺少主机名"

        if _is_private_host(parsed.hostname):
            return f"安全限制：不允许访问内网或本机地址 ({parsed.hostname})"

        try:
            extra_headers = headers or {}
            if method.upper() == "POST":
                resp = requests.post(url, json=body, headers=extra_headers, timeout=15)
            else:
                resp = requests.get(url, headers=extra_headers, timeout=15)

            status = resp.status_code
            try:
                content = json.dumps(resp.json(), ensure_ascii=False, indent=2)
            except Exception:
                content = resp.text

            if len(content) > _MAX_RESPONSE_LENGTH:
                content = (
                    content[:_MAX_RESPONSE_LENGTH]
                    + f"\n... [响应已截断，完整长度 {len(content)} 字符]"
                )

            return f"HTTP {status}\n{content}"
        except requests.exceptions.Timeout:
            return "请求超时（15s），请检查目标服务是否可达或增大超时时间"
        except requests.exceptions.TooManyRedirects:
            return "重定向次数过多，请检查 URL 是否正确"
        except requests.exceptions.RequestException as e:
            return f"请求失败：{e}"
