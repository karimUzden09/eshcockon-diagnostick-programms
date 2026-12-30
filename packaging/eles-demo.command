#!/bin/sh
set -eu
cd "$(dirname "$0")"
echo 'Эшкакон · 12 циклов опроса без подключения к порту'
echo 'В каждом пятом ответе эмулятор намеренно повредит первый блок.'
./eles-collector --demo --profile A --count 12 --interval-ms 250 --fault-every 5
./eles-collector --status --profile A
echo 'Ожидается 10 показаний и 12 блоков счётчиков.'
printf 'Архив и журнал сохранены в %s/eles-demo.sqlite\n' "$PWD"
