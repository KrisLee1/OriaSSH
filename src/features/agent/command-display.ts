// Format a preview from literal arguments. SSH execution is handled in Rust.
export function displayCommand(argv: string[]) {
  return argv
    .map((arg, i) => {
      const literal = /^[a-zA-Z0-9_./,:@%+=-]+$/.test(arg);
      const special =
        i === 0 &&
        (arg.includes("=") ||
          /^(if|then|else|elif|fi|do|done|case|esac|while|until|for|in|time|function|select|coproc)$/.test(
            arg,
          ));
      return literal && !special
        ? arg
        : "'" + arg.replaceAll("'", "'\\''") + "'";
    })
    .join(" ");
}
