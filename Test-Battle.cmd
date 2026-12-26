@echo off
cd /d "%~dp0" || exit /b 1
if exist ".\cossacks-remake.exe" (
    ".\cossacks-remake.exe" --test-battle %*
) else (
    cargo run --release -p client --bin cossacks-remake -- --test-battle %*
)
if errorlevel 1 pause
