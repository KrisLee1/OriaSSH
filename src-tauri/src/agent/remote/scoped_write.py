"""Receive one bounded body and an explicit commit byte over an authenticated channel."""
import base64
import ctypes
import errno
import fcntl
import hashlib
import json
import os
import secrets
import stat
import sys

selection = json.loads(base64.b64decode(sys.argv[1]))
root, path = selection[:2]
directory = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW


class Refused(Exception):
    pass


def opened_path(fd):
    if sys.platform.startswith("linux"):
        return os.readlink("/proc/self/fd/" + str(fd))
    if sys.platform == "darwin":
        return os.fsdecode(fcntl.fcntl(fd, fcntl.F_GETPATH, bytes(1024)).split(b"\0", 1)[0])
    raise Refused("unsafe_target")


def parent_fd(parent):
    fd = os.open("/", directory)
    try:
        for part in parent.split("/")[1:]:
            if part:
                # An unrelated account must not be able to move an opened subtree
                # out of the grant. Sticky ancestors such as /tmp protect owned children.
                ancestor = os.fstat(fd)
                if (ancestor.st_uid not in (0, os.geteuid()) or
                        (ancestor.st_mode & 0o022 and not ancestor.st_mode & stat.S_ISVTX)):
                    raise Refused("unsafe_target")
                child = os.open(part, directory, dir_fd=fd)
                os.close(fd)
                fd = child
        check_parent(fd, parent)
        return fd
    except BaseException:
        os.close(fd)
        raise


def check_parent(fd, path):
    info = os.fstat(fd)
    if opened_path(fd) != path or info.st_uid not in (0, os.geteuid()) or info.st_mode & 0o022:
        raise Refused("unsafe_target")


def version(info):
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_mode & 0o6000:
        raise Refused("unsafe_target")
    attrs = (info.st_dev, info.st_ino, info.st_size, info.st_ctime_ns, info.st_mtime_ns)
    return hashlib.sha256(repr(attrs).encode()).hexdigest()


def inspect(fd, name):
    try:
        return version(os.stat(name, dir_fd=fd, follow_symlinks=False))
    except FileNotFoundError:
        return None


def store(fd, body):
    view = memoryview(body)
    while view:
        n = os.write(fd, view)
        if not n:
            raise OSError()
        view = view[n:]


def create(fd, parent, name, body):
    # Publish the fully written private file without ever replacing a competing name.
    temp = ".oriassh-" + secrets.token_hex(16)
    handle = os.open(temp, os.O_CREAT | os.O_EXCL | os.O_WRONLY | os.O_NOFOLLOW, 0o600, dir_fd=fd)
    try:
        store(handle, body)
        os.fsync(handle)
        check_parent(fd, parent)
        if opened_path(handle) != os.path.join(parent, temp):
            raise Refused("unsafe_target")
        try:
            os.link(temp, name, src_dir_fd=fd, dst_dir_fd=fd, follow_symlinks=False)
        except FileExistsError:
            raise Refused("file_exists")
    finally:
        os.close(handle)
        os.unlink(temp, dir_fd=fd)


def replace(fd, parent, name, body, expected):
    # Pin the reviewed inode. Never truncate by pathname or follow a replacement link.
    if inspect(fd, name) != expected:
        raise Refused("version_conflict")
    flags = os.O_WRONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_NOCTTY
    if sys.platform.startswith("linux"):
        pin = os.open(name, os.O_PATH | os.O_NOFOLLOW, dir_fd=fd)
        try:
            if version(os.fstat(pin)) != expected:
                raise Refused("version_conflict")
            handle = os.open("/proc/self/fd/" + str(pin), flags & ~os.O_NOFOLLOW)
        finally:
            os.close(pin)
    else:
        handle = os.open(name, flags, dir_fd=fd)
    try:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        check_parent(fd, parent)
        if opened_path(handle) != path or version(os.fstat(handle)) != expected:
            raise Refused("version_conflict")
        store(handle, body)
        os.ftruncate(handle, len(body))
        os.fsync(handle)
        if opened_path(handle) != path or not os.path.samestat(os.stat(name, dir_fd=fd, follow_symlinks=False), os.fstat(handle)):
            raise OSError()
    finally:
        os.close(handle)


def rename_exclusive(fd, name, destination):
    libc = ctypes.CDLL(None, use_errno=True)
    if sys.platform.startswith("linux"):
        rename = libc.renameat2
        flag = 1  # RENAME_NOREPLACE
    elif sys.platform == "darwin":
        rename = libc.renameatx_np
        flag = 4  # RENAME_EXCL
    else:
        raise Refused("unsafe_target")
    rename.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint)
    rename.restype = ctypes.c_int
    if rename(fd, os.fsencode(name), fd, os.fsencode(destination), flag):
        if ctypes.get_errno() == errno.EEXIST:
            raise Refused("file_exists")
        raise Refused("unsafe_target")


def mutation(parent, name, destination):
    if destination is not None and (destination in ("", ".", "..", name)
            or len(os.fsencode(destination)) > 255 or "/" in destination
            or "\x00" in destination):
        raise Refused("unsafe_target")
    fd = parent_fd(parent)
    try:
        original = None
        if destination is not None:
            try:
                original = os.stat(name, dir_fd=fd, follow_symlinks=False)
            except FileNotFoundError:
                raise Refused("file_missing")
            if not (stat.S_ISREG(original.st_mode) or stat.S_ISDIR(original.st_mode)):
                raise Refused("unsafe_target")
        print("ready", flush=True)
        if sys.stdin.buffer.read(1) != b"!":
            raise Refused("write_denied")
        check_parent(fd, parent)
        if destination is None:
            try:
                os.mkdir(name, 0o755, dir_fd=fd)
            except FileExistsError:
                raise Refused("file_exists")
        else:
            try:
                current = os.stat(name, dir_fd=fd, follow_symlinks=False)
            except FileNotFoundError:
                raise Refused("version_conflict")
            if not os.path.samestat(original, current) or original.st_ctime_ns != current.st_ctime_ns:
                raise Refused("version_conflict")
            rename_exclusive(fd, name, destination)
        return "done"
    finally:
        os.close(fd)


def run():
    parent, name = os.path.split(path)
    if (not path.startswith("/") or any(p in ("", ".", "..") for p in path.split("/")[1:])
            or path == root or os.path.commonpath((root, path)) != root):
        raise Refused("unsafe_target")
    if len(selection) == 3:
        return mutation(parent, name, selection[2])
    size, digest, expected = selection[2:]
    if not 0 <= size <= 262144:
        raise Refused("unsafe_target")
    fd = parent_fd(parent)
    try:
        current = inspect(fd, name)
        if expected is None and current is not None:
            return "exists " + current
        if expected != current:
            raise Refused("version_conflict")
        print("ready", flush=True)
        body = sys.stdin.buffer.read(size)
        if len(body) != size or sys.stdin.buffer.read(1) != b"!" or hashlib.sha256(body).hexdigest() != digest:
            raise Refused("write_denied")
        check_parent(fd, parent)
        if expected is None:
            create(fd, parent, name, body)
        else:
            replace(fd, parent, name, body, expected)
        return "done"
    finally:
        os.close(fd)


try:
    print(run(), flush=True)
except Refused as e:
    print(str(e), flush=True)
except (OSError, ValueError, AttributeError):
    # A write or fsync may already have reached the filesystem.
    print("io_error", flush=True)
