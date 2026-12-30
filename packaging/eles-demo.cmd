@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0" || exit /b 1
echo Эшкакон. 12 циклов опроса без подключения к порту.
echo В каждом пятом ответе эмулятор намеренно повредит первый блок.
eles-collector.exe --demo --profile A --count 12 --interval-ms 250 --fault-every 5
if errorlevel 1 goto failed
eles-collector.exe --status --profile A
if errorlevel 1 goto failed
echo Ожидается 10 показаний и 12 блоков счётчиков.
echo Архив и журнал сохранены в eles-demo.sqlite рядом с программой.
pause
exit /b 0
:failed
echo Проверка завершилась с ошибкой.
pause
exit /b 1
