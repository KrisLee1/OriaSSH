"""One authenticated task, one private cache. Requests and replies are bounded JSON lines."""
import base64
from functools import lru_cache
import contextlib
import ctypes
import fcntl
import hashlib
import json
import os
import resource
from shutil import which
import select
import signal
import stat
import subprocess
import sys
import tempfile
import time

MAX_FILE = 262144
DIR = os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY
BLOCKED = {".git", ".ssh", ".gnupg", ".aws", ".codex", ".agents"}
input_stream = sys.stdin.buffer


class Refused(Exception):
    pass


def reply(**value):
    print(json.dumps(value, separators=(",", ":")), flush=True)


def receive():
    line = input_stream.readline(480000)
    if not line:
        raise EOFError()
    if not line.endswith(b"\n"):
        raise Refused("request_too_large")
    return json.loads(line)


def pinned(fd):
    if sys.platform.startswith("linux"):
        return os.readlink("/proc/self/fd/" + str(fd))
    if sys.platform == "darwin":
        return os.fsdecode(fcntl.fcntl(fd, fcntl.F_GETPATH, bytes(1024)).split(b"\0", 1)[0])
    raise Refused("unsupported_host")


def safe_path(path):
    return (isinstance(path, str) and path.startswith("/") and len(path.encode()) <= 4096
            and all(p not in BLOCKED | {"", ".", ".."} for p in path.split("/")[1:])
            and all(ord(c) >= 32 and ord(c) != 127 for c in path))


def check_dir(fd, name, private=False):
    s = os.fstat(fd)
    if (pinned(fd) != name or s.st_uid not in (0, os.geteuid())
            or s.st_mode & 0o022 and (private or not s.st_mode & stat.S_ISVTX)):
        raise Refused("unsafe_directory")


@contextlib.contextmanager
def directory(path, private=False):
    fd = os.open("/", DIR)
    name = "/"
    try:
        for part in path.split("/")[1:]:
            if part:
                check_dir(fd, name)
                child = os.open(part, DIR, dir_fd=fd)
                os.close(fd)
                fd = child
                name = os.path.join(name, part)
        check_dir(fd, name, private)
        yield fd
    finally:
        os.close(fd)


def version(s):
    attrs = (s.st_dev, s.st_ino, s.st_size, s.st_ctime_ns, s.st_mtime_ns)
    return hashlib.sha256(repr(attrs).encode()).hexdigest()


def regular(s):
    if not stat.S_ISREG(s.st_mode) or s.st_nlink != 1 or s.st_mode & 0o6000:
        raise Refused("unsafe_file")


@contextlib.contextmanager
def file_handle(fd, name, path, write=False):
    regular(os.stat(name, dir_fd=fd, follow_symlinks=False))
    flags = (os.O_WRONLY if write else os.O_RDONLY) | os.O_NONBLOCK | os.O_NOCTTY
    if sys.platform.startswith("linux"):
        probe = os.open(name, os.O_PATH | os.O_NOFOLLOW, dir_fd=fd)
        try:
            regular(os.fstat(probe))
            h = os.open("/proc/self/fd/" + str(probe), flags)
        finally:
            os.close(probe)
    else:
        h = os.open(name, flags | os.O_NOFOLLOW, dir_fd=fd)
    try:
        regular(os.fstat(h))
        if pinned(h) != path:
            raise Refused("scope_changed")
        yield h
    finally:
        os.close(h)


def commit():
    reply(event="commit")
    if receive() != {"go": True}:
        raise Refused("cancelled")


def endpoint(root, path):
    if not safe_path(root) or not safe_path(path) or os.path.commonpath((root,path)) != root:
        raise Refused("outside_project")


def read_file(root, r):
    path = r["path"]
    endpoint(root, path)
    parent, name = os.path.split(path)
    offset = r.get("offset", 0)
    if not 0 <= offset <= 2**63-1:
        raise Refused("invalid_offset")
    if r["action"] == "list":
        import itertools
        if offset > 1000000:
            raise Refused("invalid_offset")
        with directory(path) as fd, os.scandir(fd) as entries:
            page = [e.name for e in itertools.islice((e for e in entries if e.name not in BLOCKED), offset, offset + 65)]
            check_dir(fd,path)
        return dict(names=page[:64], nextOffset=offset+64 if len(page)>64 else None)
    with directory(parent) as fd, file_handle(fd,name,path) as h:
        before = os.fstat(h)
        data = os.pread(h,32768,offset)
        if version(os.fstat(h)) != version(before) or pinned(h) != path:
            raise Refused("version_conflict")
        return dict(data=base64.b64encode(data).decode(),encoding="base64",version=version(before),
                    nextOffset=offset+len(data) if offset+len(data)<before.st_size else None)


def write_file(root,r):
    path = r["path"]
    endpoint(root,path)
    if path == root:
        raise Refused("invalid_target")
    parent,name = os.path.split(path)
    body = base64.b64decode(r["data"],validate=True)
    if len(body)>MAX_FILE:
        raise Refused("input_too_large")
    expected = r.get("version")
    with directory(parent,True) as fd:
        if expected is None:
            try:
                s = os.stat(name,dir_fd=fd,follow_symlinks=False)
            except FileNotFoundError:
                pass
            else:
                regular(s)
                return dict(code="file_exists",version=version(s))
            commit()
            temp = ".oria-task-" + os.urandom(16).hex()
            handle = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=fd)
            try:
                with os.fdopen(handle, "wb", closefd=False) as staged:
                    staged.write(body)
                    staged.flush()
                os.fsync(handle)
                check_dir(fd, parent, True)
                if pinned(handle) != os.path.join(parent, temp):
                    raise Refused("scope_changed")
                os.link(temp, name, src_dir_fd=fd, dst_dir_fd=fd, follow_symlinks=False)
            finally:
                os.close(handle)
                os.unlink(temp, dir_fd=fd)
        else:
            with file_handle(fd,name,path,True) as h:
                fcntl.flock(h,fcntl.LOCK_EX|fcntl.LOCK_NB)
                if version(os.fstat(h))!=expected:
                    raise Refused("version_conflict")
                commit()
                check_dir(fd,parent,True)
                if pinned(h)!=path or version(os.fstat(h))!=expected:
                    raise Refused("version_conflict")
                view=memoryview(body)
                while view:
                    n=os.write(h,view)
                    if n<=0: raise OSError()
                    view=view[n:]
                os.ftruncate(h,len(body))
                os.fsync(h)
                if pinned(h)!=path or not os.path.samestat(os.stat(name, dir_fd=fd, follow_symlinks=False), os.fstat(h)): raise OSError()
        return dict(path=path,bytesWritten=len(body),version=version(os.stat(name,dir_fd=fd,follow_symlinks=False)))


def inventory(fd,name,path,items):
    if len(items)>=256 or not safe_path(path) or sum(len(k.encode()) for k in items)+len(path.encode())>48000:
        raise Refused("delete_scope_limit")
    s=os.stat(name,dir_fd=fd,follow_symlinks=False)
    is_dir=stat.S_ISDIR(s.st_mode)
    if not is_dir: regular(s)
    items[path]=(s.st_dev,s.st_ino,s.st_mode,s.st_size,s.st_mtime_ns,s.st_ctime_ns)
    if is_dir:
        child=os.open(name,DIR,dir_fd=fd)
        try:
            check_dir(child,path,True)
            with os.scandir(child) as entries:
                for entry in entries:
                    inventory(child,entry.name,os.path.join(path,entry.name),items)
        finally:
            os.close(child)


def no_replace(fd,source,dest):
    libc=ctypes.CDLL(None,use_errno=True)
    args=(fd,os.fsencode(source),fd,os.fsencode(dest))
    rc=libc.renameatx_np(*args,4) if sys.platform=="darwin" else libc.renameat2(*args,1)
    if rc:
        raise OSError(ctypes.get_errno(),"rename failed")


def restore_deletions(staged, removed):
    recovery = {}
    for fd, name, temporary, original in reversed(staged):
        if original in removed:
            continue
        try:
            no_replace(fd, temporary, name)
        except OSError:
            recovery[original] = os.path.join(os.path.dirname(original), temporary)
    return recovery


def delete(root, request):
    targets = sorted(set(request["paths"]))
    if not 1 <= len(targets) <= 256:
        raise Refused("delete_scope_limit")
    with contextlib.ExitStack() as stack:
        parents = {}
        expected = {}
        for path in targets:
            endpoint(root, path)
            if path == root or any(path.startswith(p + "/") for p in targets):
                raise Refused("invalid_target")
            parent, name = os.path.split(path)
            fd = stack.enter_context(directory(parent, True))
            try:
                inventory(fd, name, path, expected)
            except FileNotFoundError:
                # A renewed preview may omit top-level targets that ceased to exist.
                if request.get("refresh") and not os.path.lexists(path):
                    continue
                raise
            parents[path] = (fd, parent, name)
        if not expected:
            return dict(code="targets_gone")
        versions = {p: hashlib.sha256(repr(v).encode()).hexdigest() for p, v in expected.items()}
        reply(event="delete", paths=list(expected), versions=versions)
        if receive() != {"go": True}:
            raise Refused("cancelled")

        staged = []
        removed = []
        try:
            for path, (fd, parent, name) in parents.items():
                check_dir(fd, parent, True)
                current = {}
                inventory(fd, name, path, current)
                selected = {p: v for p, v in expected.items() if p == path or p.startswith(path + "/")}
                if current != selected:
                    raise Refused("version_conflict")
                temporary = ".oria-delete-" + os.urandom(16).hex()
                no_replace(fd, name, temporary)
                staged.append((fd, name, temporary, path))
                moved = {}
                alt = os.path.join(parent, temporary)
                inventory(fd, temporary, alt, moved)
                mapped = {path + k[len(alt):]: v for k, v in moved.items()}
                # Renaming the selected root itself may change only its ctime.
                if mapped.keys() != current.keys() or any(
                    (v[:-1] != mapped[k][:-1]) if k == path else (v != mapped[k])
                    for k, v in current.items()
                ):
                    raise Refused("version_conflict")
                expected[path] = mapped[path]

            for fd, name, temporary, path in staged:
                parent = parents[path][1]
                members = (p for p in expected if p == path or p.startswith(path + "/"))
                for original in sorted(members, key=lambda p: -p.count("/")):
                    actual = os.path.join(parent, temporary) + original[len(path):]
                    with directory(os.path.dirname(actual), True) as holder:
                        leaf = os.path.basename(actual)
                        s = os.stat(leaf, dir_fd=holder, follow_symlinks=False)
                        info = (s.st_dev, s.st_ino, s.st_mode, s.st_size, s.st_mtime_ns, s.st_ctime_ns)
                        if stat.S_ISDIR(s.st_mode):
                            # Removing reviewed children changes directory times and size.
                            if info[:3] != expected[original][:3]:
                                raise Refused("version_conflict")
                            os.rmdir(leaf, dir_fd=holder)
                        else:
                            if info != expected[original]:
                                raise Refused("version_conflict")
                            os.unlink(leaf, dir_fd=holder)
                        removed.append(original)
        except (OSError, Refused) as error:
            recovery = restore_deletions(staged, removed)
            if removed or recovery:
                return dict(code="delete_outcome_unknown", deleted=removed, recovery=recovery)
            if isinstance(error, FileNotFoundError):
                raise Refused("version_conflict")
            raise
        return dict(deleted=removed)


def snapshot(src,dst,budget):
    with directory(src) as fd, os.scandir(fd) as entries:
        for entry in entries:
            name=entry.name
            if name in BLOCKED or name.startswith(".oria-"):continue
            path=os.path.join(src,name)
            info=os.stat(name,dir_fd=fd,follow_symlinks=False)
            budget[0]+=1
            if budget[0]>50000:raise Refused("project_too_large")
            target=os.path.join(dst,name)
            if stat.S_ISDIR(info.st_mode):
                os.mkdir(target,0o700)
                snapshot(path,target,budget)
            elif stat.S_ISREG(info.st_mode):
                budget[1]+=info.st_size
                if budget[1]>512*1024*1024:raise Refused("project_too_large")
                with file_handle(fd,name,path) as h,open(target,"xb") as out:
                    left=info.st_size
                    while left:
                        data=os.read(h,min(left,65536))
                        if not data:raise Refused("version_conflict")
                        out.write(data)
                        left-=len(data)
                    if version(os.fstat(h))!=version(info) or pinned(h)!=path:raise Refused("version_conflict")
                os.chmod(target,0o700 if info.st_mode&0o111 else 0o600)


@lru_cache(maxsize=1)
def runner():
    if sys.platform=="darwin" and os.access("/usr/bin/sandbox-exec",os.X_OK):
        cmd=["/usr/bin/sandbox-exec","-p","(version 1)(deny default)(allow file-read* process-exec sysctl-read)","/usr/bin/true"]
        name="sandbox-exec"
    elif sys.platform.startswith("linux") and os.access("/usr/bin/bwrap",os.X_OK):
        cmd=["/usr/bin/bwrap","--die-with-parent","--unshare-all","--cap-drop","ALL","--ro-bind","/","/","--","/usr/bin/true"]
        name="bubblewrap"
    else:
        return None
    try:
        result=subprocess.run(cmd,stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=3,env={})
        return name if result.returncode==0 else None
    except (OSError,subprocess.SubprocessError):
        return None


TOOL_PATH="/opt/oriassh-toolchain/bin:/usr/bin:/bin"


def project_tool(work, tool):
    if tool=="auto":
        manifests=(("Cargo.toml","cargo"),("package.json","npm"),("GNUmakefile","make"),("makefile","make"),("Makefile","make"))
        tool=next((candidate for name,candidate in manifests if os.path.isfile(os.path.join(work,name))),None)
    if not tool or not which(tool,path=TOOL_PATH):
        raise Refused("project_toolchain_unavailable")
    return tool


def build(root,r,cache):
    engine=runner()
    if not engine:raise Refused("isolated_runner_unavailable")
    if os.path.commonpath([root,cache]) == root: raise Refused("workspace_inside_project")
    with tempfile.TemporaryDirectory(prefix="build-",dir=os.path.dirname(cache)) as work:
        snapshot(root,work,[0,0])
        action=r["action"]
        tool=project_tool(work,r["tool"])
        args={"make":["make",action],"cargo":["cargo",action],"npm":["npm","run",action]}[tool]
        filt=r.get("filter","")
        if tool=="cargo" and action=="test" and filt:
            if filt.startswith("-"):raise Refused("invalid_filter")
            args.append(filt)
        env={"PATH":TOOL_PATH,"HOME":work,"TMPDIR":work,"LANG":"C","CI":"1",
             "ORIA_TEST_FILTER":filt,"VERBOSE":"1" if r.get("verbose") else "0","XDG_CACHE_HOME":cache}
        if engine=="bubblewrap":
            args=["/usr/bin/bwrap","--die-with-parent","--new-session","--unshare-all","--cap-drop","ALL",
                  "--proc","/proc","--dev","/dev","--tmpfs","/tmp",
                  "--bind",work,"/work","--bind",cache,"/cache","--chdir","/work"]+sum(
                  (["--ro-bind",p,p] for p in ("/usr/bin","/usr/lib","/usr/lib64","/usr/share","/usr/include","/bin","/lib","/lib64","/opt/oriassh-toolchain") if os.path.exists(p)),[])+["--"]+args
            env.update(HOME="/work",TMPDIR="/tmp",XDG_CACHE_HOME="/cache")
        else:
            def sub(p):return "(subpath "+json.dumps(p)+")"
            # Only immutable OS/toolchain files, the source copy and task-private cache.
            allowed=["/System/Library","/usr/bin","/usr/lib","/usr/libexec","/usr/share","/bin",
                     "/Library/Developer/CommandLineTools","/Applications/Xcode.app/Contents/Developer","/opt/oriassh-toolchain"]
            profile='(version 1)(deny default)(import "dyld-support.sb")'+"(allow process-fork process-exec)(allow signal (target same-sandbox))(allow sysctl-read)(allow file-read-metadata)(allow file-read* file-map-executable "+" ".join(map(sub,allowed+[work,cache]))+' (literal "/dev/null") (literal "/dev/urandom"))(allow file-write* '+sub(work)+" "+sub(cache)+' (literal "/dev/null"))'
            make="/Library/Developer/CommandLineTools/usr/bin/make"
            if tool=="make" and os.path.exists(make):args[0]=make
            args=["/usr/bin/sandbox-exec","-p",profile]+args
        env.update(CARGO_HOME=os.path.join(env["XDG_CACHE_HOME"],"cargo"), CARGO_NET_OFFLINE="true",
                   npm_config_cache=os.path.join(env["XDG_CACHE_HOME"],"npm"), npm_config_offline="true")
        def limits():
            resource.setrlimit(resource.RLIMIT_CPU,(300,300))
            resource.setrlimit(resource.RLIMIT_FSIZE,(128*1024*1024,128*1024*1024))
            resource.setrlimit(resource.RLIMIT_NOFILE,(128,128))
        commit()
        proc=subprocess.Popen(args,cwd=work,env=env,stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT,start_new_session=True,preexec_fn=limits)
        start=time.monotonic()
        try:
            while True:
                if time.monotonic()-start>600:raise Refused("build_timeout")
                readable,_,_=select.select([proc.stdout,input_stream],[],[],0.25)
                if input_stream in readable:
                    receive()
                    raise Refused("cancelled")
                if proc.stdout in readable:
                    data=os.read(proc.stdout.fileno(),8192)
                    if not data:break
                    reply(event="output",data=base64.b64encode(data).decode())
            code=proc.wait(timeout=5)
        finally:
            try:os.killpg(proc.pid,signal.SIGKILL)
            except ProcessLookupError:pass
            proc.wait()
        result=dict(exitCode=code)
        if code==0 and r.get("artifact"):
            path=os.path.join(work,r["artifact"])
            endpoint(work,path)
            parent,name=os.path.split(path)
            with directory(parent) as fd, file_handle(fd,name,path) as h:
                before=os.fstat(h)
                if before.st_size>MAX_FILE:raise Refused("artifact_too_large")
                data=os.pread(h,MAX_FILE+1,0)
                if version(os.fstat(h))!=version(before) or pinned(h)!=path:raise Refused("version_conflict")
                result["artifact"]=dict(path=r["artifact"],encoding="base64",data=base64.b64encode(data).decode())
        return result



def main():
    # The source is fixed by OriaSSH. The CLI never supplies Python or shell code.
    selection=json.loads(base64.b64decode(sys.argv[1]))
    initial=selection[0]
    endpoint(initial,initial)
    with directory(initial),tempfile.TemporaryDirectory(prefix=".oria-development-") as temp:
        cache=os.path.join(os.path.realpath(temp),"cache")
        os.mkdir(cache,0o700)
        tool=selection[2] if len(selection)>2 else "make"
        available=tool=="auto" or which(tool,path=TOOL_PATH)
        reply(event="ready",runner=runner() if available else None)
        while True:
            r=receive()
            try:
                root=r["root"]
                endpoint(root,root)
                action=r["action"]
                if action in ("read","list"):out=read_file(root,r)
                elif action=="write":out=write_file(root,r)
                elif action=="delete":out=delete(root,r)
                elif action in ("build","test"):out=build(root,r,cache)
                else:raise Refused("invalid_action")
                reply(event="done",result=out)
            except (Refused,OSError,ValueError,KeyError,subprocess.SubprocessError) as error:
                reply(event="done",result={"code":str(error) if isinstance(error,Refused) else "io_error"})


try:main()
except (EOFError,BrokenPipeError):pass
