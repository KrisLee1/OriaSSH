"""One SSH channel, one reviewed target. Serve only the SFTP v3 read requests for it."""
import base64
import errno
import fcntl
import itertools
import json
import os
import stat
import struct
import sys

root, path, listing, offset = json.loads(base64.b64decode(sys.argv[1]))
u32 = struct.Struct(">I")
u64 = struct.Struct(">Q")


def field(data):
    return u32.pack(len(data)) + data


def send(kind, payload):
    sys.stdout.buffer.write(field(bytes([kind]) + payload))
    sys.stdout.buffer.flush()


def opened_path(fd):
    if sys.platform.startswith("linux"):
        return os.readlink("/proc/self/fd/" + str(fd))
    if sys.platform == "darwin":
        value = fcntl.fcntl(fd, fcntl.F_GETPATH, bytes(1024))
        return os.fsdecode(value.split(b"\0", 1)[0])
    raise OSError(errno.ENOTSUP, "descriptor paths unavailable")


def open_target():
    # Reject symlinks in every component, including the configured root.
    # Check the final open handle to catch a directory renamed during lookup.
    parts = path.split("/")[1:] if path != "/" else []
    if not path.startswith("/") or any(p in ("", ".", "..") for p in parts):
        raise PermissionError()
    if os.path.commonpath([root, path]) != root:
        raise PermissionError()
    directory = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    fd = os.open("/", directory)
    try:
        for index, part in enumerate(parts):
            flags = directory
            if index == len(parts) - 1 and not listing:
                if not stat.S_ISREG(os.stat(part, dir_fd=fd, follow_symlinks=False).st_mode):
                    raise PermissionError()
                flags = os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW | os.O_NOCTTY
            if not listing and index == len(parts) - 1 and sys.platform.startswith("linux"):
                # Inspect the inode without opening a device if the leaf changes type.
                probe = os.open(part, os.O_PATH | os.O_NOFOLLOW, dir_fd=fd)
                try:
                    if not stat.S_ISREG(os.fstat(probe).st_mode):
                        raise PermissionError()
                    child = os.open("/proc/self/fd/" + str(probe), os.O_RDONLY | os.O_NONBLOCK)
                finally:
                    os.close(probe)
            else:
                child = os.open(part, flags, dir_fd=fd)
            os.close(fd)
            fd = child
        mode = os.fstat(fd).st_mode
        if opened_path(fd) != path or not (stat.S_ISDIR(mode) if listing else stat.S_ISREG(mode)):
            raise PermissionError()
        return fd
    except BaseException:
        os.close(fd)
        raise


def status(request, code):
    send(101, request + u32.pack(code) + field(b"") + field(b""))


# The actual path is pinned by the authenticated request. SFTP exposes only "item".
handle = field(b"1")
item = field(b"item")
fd = None
listed = False
while True:
    prefix = sys.stdin.buffer.read(4)
    if len(prefix) != 4:
        break
    size = u32.unpack(prefix)[0]
    if not 5 <= size <= 4096:
        break
    packet = sys.stdin.buffer.read(size)
    if len(packet) != size:
        break
    kind, request, data = packet[0], packet[1:5], packet[5:]
    if kind == 1:
        send(2, u32.pack(3))
        continue
    try:
        if fd is None and ((listing and kind == 11 and data == item) or
                           (not listing and kind == 3 and data == item + u32.pack(1) + u32.pack(0))):
            fd = open_target()
            send(102, request + handle)
        elif fd is not None and kind == 8 and data == handle:
            send(105, request + u32.pack(1) + u64.pack(os.fstat(fd).st_size))
        elif fd is not None and not listing and kind == 5 and data.startswith(handle) and len(data) == len(handle) + 12:
            pos, length = struct.unpack(">QI", data[len(handle):])
            if pos != offset or length > 32768:
                raise PermissionError()
            block = os.pread(fd, length, pos)
            if opened_path(fd) != path:
                raise PermissionError()
            if block:
                send(103, request + field(block))
            else:
                status(request, 1)
        elif fd is not None and listing and kind == 12 and data == handle and not listed:
            listed = True
            with os.scandir(fd) as entries:
                names = [field(entry.name.encode()) + field(b"") + u32.pack(0)
                         for entry in itertools.islice(entries, offset, offset + 64)]
            if opened_path(fd) != path:
                raise PermissionError()
            if names:
                send(104, request + u32.pack(len(names)) + b"".join(names))
            else:
                status(request, 1)
        elif fd is not None and kind == 4 and data == handle:
            os.close(fd)
            status(request, 0)
            break
        else:
            status(request, 8)
    except (OSError, ValueError, OverflowError, AttributeError):
        status(request, 3)
