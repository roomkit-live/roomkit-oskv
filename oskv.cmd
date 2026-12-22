@echo off
rem Windows counterpart of ./oskv for PowerShell and cmd. Git for Windows
rem supplies the shell, so both launchers accept the same commands.
setlocal
set "bash=%ProgramFiles%\Git\bin\bash.exe"
if not exist "%bash%" set "bash=%LOCALAPPDATA%\Programs\Git\bin\bash.exe"
if not exist "%bash%" (
  echo Install Git for Windows to run OSKV from source. 1>&2
  exit /b 1
)
rem The TLS library needs NASM unless it uses its prebuilt assembly.
if not defined AWS_LC_SYS_PREBUILT_NASM set "AWS_LC_SYS_PREBUILT_NASM=1"
rem Forward slashes keep dirname working inside the POSIX launcher.
set "here=%~dp0"
"%bash%" "%here:\=/%oskv" %*
