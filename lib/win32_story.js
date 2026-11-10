// Copilot session: fe191e83-fcaf-45a1-aee2-865fe2592e65; title: Story tab grouping
// WSH supplies the console handles PowerShell needs when the parent is Wish.
function quote(value) {
	return '"' + value.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/g, '$1$1') + '"';
}

try {
	if (WScript.Arguments.length !== 4) {
		throw new Error("Invalid story launcher arguments");
	}
	var command = [
		quote(WScript.Arguments(0)),
		"-NoLogo -NoProfile -NonInteractive -File",
		quote(WScript.Arguments(1)),
		"-Story",
		quote(WScript.Arguments(2)),
		"-Organization",
		quote(WScript.Arguments(3))
	].join(" ");
	var child = new ActiveXObject("WScript.Shell").Exec(command);
	WScript.StdOut.Write(child.StdOut.ReadAll());
	WScript.StdErr.Write(child.StdErr.ReadAll());
	WScript.Quit(child.ExitCode);
} catch (error) {
	WScript.StdOut.Write("launcher-error: " + error.message + "\n");
	WScript.Quit(1);
}
