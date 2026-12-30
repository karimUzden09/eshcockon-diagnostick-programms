# Пробы интерфейса Эшкакона

Два автономных примера для сравнения запуска и отрисовки Iced и GPUI. Оба используют [числовую таблицу](crates/telemetry/reference/volume.csv). Они работают без подключения к порту, DOM2000 и операторским базам.

Запускайте из корня ветки `experiments/ui-probes`.

```sh
cargo run --locked --manifest-path experiments/ui-probe/Cargo.toml
cargo run --locked --manifest-path experiments/gpui-probe/Cargo.toml
```

Для сравнения используйте одинаковый размер окна и профиль сборки на одном ПК. Зафиксируйте платформу, адаптер, время старта и расход памяти. Возможность запуска каждого примера зависит от платформы и доступного графического драйвера.

[Основная программа](https://github.com/karimUzden09/eshcockon-diagnostick-programms/pull/4) использует Iced с программной отрисовкой по умолчанию.
