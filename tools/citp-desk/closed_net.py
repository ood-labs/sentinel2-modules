"""Keeps the stand-in desk on this computer: every socket it opens stands on 127.0.0.1. Standard library only."""
import ipaddress
import socket
import sys


class Refused(Exception):
    pass


class Cast:
    """One group on one interface: a socket that hears it and one that sends to it (macOS sends from no group's address)."""

    def __init__(self, ear, mouth):
        self.ear, self.mouth = ear, mouth
        self.recvfrom, self.settimeout, self.sendto = ear.recvfrom, ear.settimeout, mouth.sendto

    def close(self):
        self.ear.close()
        self.mouth.close()


class Place:
    """This computer alone: which peers the desk may speak to, and its multicast and TCP sockets."""

    def __init__(self, interface):
        if interface != '127.0.0.1':
            raise Refused(f'{interface} is refused: the stand-in desk stays on this computer, 127.0.0.1')
        self.address = ipaddress.IPv4Address(interface)
        self.network = ipaddress.ip_network('127.0.0.0/8')

    def allows(self, host):
        try:
            return ipaddress.IPv4Address(host) in self.network
        except ValueError:
            return False

    def multicast(self, group, port):
        """Hears `group` on 127.0.0.1 alone, and sends to it no further than this computer."""
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        if hasattr(socket, 'SO_REUSEPORT'):
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
        here = self.address.packed
        # Bound to the interface on Windows and to the group elsewhere: never to every address of the computer.
        sock.bind((str(self.address) if sys.platform == 'win32' else group, port))
        if sys.platform.startswith('linux'):
            sock.setsockopt(socket.IPPROTO_IP, 49, 0)  # IP_MULTICAST_ALL: groups other sockets joined elsewhere
        sock.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, socket.inet_aton(group) + here)
        try:
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4 << 20)
        except OSError:
            pass
        mouth = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        mouth.bind((str(self.address), 0))
        mouth.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, here)
        mouth.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 0)
        try:
            mouth.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 1 << 20)  # macOS sends no datagram above 9,216 bytes without it
        except OSError:
            pass
        for sock_of in (sock, mouth):  # Windows reads this on the hearing socket, the others on the sending one
            sock_of.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_LOOP, 1)
        return Cast(sock, mouth)

    def connect(self, host, port, timeout=5.0, before=None):
        if not self.allows(host):
            raise Refused(f'{host} is not on this computer: no connection is tried')
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            if before:
                before(sock)
            sock.settimeout(timeout)
            sock.bind((str(self.address), 0))
            sock.connect((host, port))
        except OSError:
            sock.close()
            raise
        return sock
