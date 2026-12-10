@echo off
set "GIT_USR_BIN=C:\Program Files\Git\usr\bin"
set "GIT_UCRT64_BIN=C:\Program Files\Git\ucrt64\bin"
set PATH=%GIT_USR_BIN%;%GIT_UCRT64_BIN%;%PATH%

if not exist "%~dp0lib\tclIndex" (
	pushd "%~dp0"
	echo source lib/class.tcl; auto_mkindex lib {*}[glob -tails -directory lib *.tcl] | "%GIT_UCRT64_BIN%\tclsh.exe"
	popd
	if not exist "%~dp0lib\tclIndex" (
		echo Failed to generate lib\tclIndex. 1>&2
		exit /b 1
	)
)

if "%~1"=="" (
	cd /d %USERPROFILE%
	start "" "%GIT_UCRT64_BIN%\wish.exe" "%~dp0git-gui.sh"
) else (
	start "" "%GIT_UCRT64_BIN%\wish.exe" "%~dp0git-gui.sh" %*
)
