@echo off
rem Build wrapper untuk pemasang: lingkungan MSVC + toolchain yang sama
rem dengan aplikasi utama. Usage: tools\installer\build.bat build --release
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
cd /d "%~dp0"
set "CARGO_TARGET_DIR=%~dp0..\..\target"
cargo +stable-x86_64-pc-windows-msvc %*
exit /b %ERRORLEVEL%
