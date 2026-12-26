<p align="center">
  <img src="banner.svg" width="100%" alt="Cossacks Remake">
</p>

<p align="center">
  <strong>Неофициальный движок для «Казаков 3» на Rust и Bevy</strong><br>
  Случайные карты, сражения на суше и на море, матчи с друзьями и повторы.
</p>

<p align="center">
  <a href="https://github.com/m07saa3/cossacks-remake-releases/releases/download/v0.1.0-preview.4/Cossacks-Remake-Windows-x64-v0.1.0-preview.4.zip"><img src="download.svg" width="340" alt="Скачать для Windows x64 (ZIP)"></a>
</p>

<p align="center">
  <strong>v0.1.0-preview.4</strong> · Тестовая сборка ·
  <a href="https://github.com/m07saa3/cossacks-remake-releases/releases/download/v0.1.0-preview.4/Cossacks-Remake-Windows-x64-v0.1.0-preview.4.zip.sha256">SHA-256</a> ·
  <a href="https://github.com/m07saa3/cossacks-remake-releases/releases">Все версии</a>
</p>

<p align="center">
  <a href="PLAY.md">Руководство игрока</a> ·
  <a href="CHANGELOG.md">Что нового</a> ·
  <a href="BUILD.md">Сборка из исходников</a> ·
  <a href="https://github.com/m07saa3/cossacks-remake-releases/issues/new">Сообщить об ошибке</a>
</p>

## Первый запуск

Для игры нужна **установленная в Steam копия Cossacks 3**. Движок загружает из неё модели, текстуры, анимации и звук. В архив они не входят.

1. **Распакуйте ZIP** в отдельную папку, например `C:\Games\CossacksRemake`.
2. **Запустите `cossacks-remake.exe`** без прав администратора. Если игра попросит указать путь, выберите папку Cossacks 3 в Steam.
3. **Создайте партию** на случайной карте или откройте сетевую комнату. При первом запуске матча дождитесь подготовки моделей.

Для быстрого знакомства с боем запустите `Test-Battle.cmd`. [Управление и горячие клавиши](PLAY.md#управление)

<details>
<summary><strong>Как проверить скачанный архив</strong></summary>

Откройте PowerShell в папке загрузок и сравните результат с файлом SHA-256 рядом с кнопкой скачивания.

```powershell
Get-FileHash .\Cossacks-Remake-Windows-x64-v0.1.0-preview.4.zip -Algorithm SHA256
```

</details>

> [!WARNING]
> Не запускайте копии `preview.1`. Microsoft Defender обнаружил угрозу в хосте этой сборки, и она не выпускалась. Если защита предупреждает об угрозе в другой версии, не запускайте файл и [сообщите об этом](https://github.com/m07saa3/cossacks-remake-releases/issues/new).

## Игра с друзьями

Установите **одну и ту же сборку** и откройте **Сетевая игра → LAN**. Здесь доступны оба способа подключения. Вкладка Online пока недоступна.

| Где играете | Что выбрать | Что нужно хосту |
| --- | --- | --- |
| Через интернет | **Белый IP** · UDP `7778` | Публичный IPv4 и общий пароль комнаты |
| В локальной сети или закрытой VPN | **LAN** · UDP `7777` | Общая сеть с гостями. Порт в интернет не открывайте |

**Хост** вводит имя, внешний IPv4 без порта и пароль, нажимает «Создать комнату» и отправляет друзьям адрес и пароль. Если публичный адрес назначен роутеру, перенаправьте UDP `7778` на тот же порт компьютера хоста.

**Гости** вводят свои имена, адрес хоста и общий пароль. Затем нажимают «Войти» → «Готов». Проброс портов гостям не нужен.

<details>
<summary><strong>Возврат в матч, приглашения и VPN</strong></summary>

- После обрыва дождитесь переподключения. После перезапуска войдите на том же компьютере под прежней учётной записью Windows. Используйте прежние имя, адрес и пароль. Игра сообщит, если не удалось сохранить билет для возврата.
- Личный код или файл `.c3join` можно использовать в разделе «По приглашению». Не публикуйте приглашения.
- Если VPN мешает прямому подключению через провайдера, добавьте `cossacks-remake.exe` в исключения раздельного туннелирования. При создании комнаты через меню отдельный сервер запускать не нужно.

[Подробнее о сетевой игре](PLAY.md#сетевая-игра)

</details>

## Возможности движка

- **Экономика и бой.** Стройте поселения, добывайте ресурсы, торгуйте, исследуйте улучшения и командуйте армией и флотом. Можно играть против компьютера.
- **Сетевая симуляция.** Хост ведёт матч без графики. Участники выполняют команды в одинаковом порядке, сверяют состояние мира и при расхождении восстанавливают его из снимка. В LAN доступна смена хоста. Для интернет-комнаты нужен исходный хост.
- **Повторы.** В `preview.4` используется формат `154`. Сохранения и повторы разных версий могут быть несовместимы.

Оригинальный клиент Cossacks 3 к матчам Remake подключиться не может. Проект ориентирован на случайные карты. Поддержка оригинальных кампаний не заявлена.

## Обратная связь

[Создайте задачу в Issues](https://github.com/m07saa3/cossacks-remake-releases/issues/new). Укажите версию из главного меню, режим, карту, нацию и шаги для повторения ошибки. Опишите ожидаемый и фактический результат. Удалите из сообщения и снимков экрана адреса, пароли и приглашения.

<details>
<summary><strong>English · Quick start</strong></summary>

Cossacks Remake is an unofficial Rust and Bevy engine for Cossacks 3. It supports random maps, multiplayer, reconnects and replays. You need your own Steam installation of Cossacks 3.

Download the Windows x64 ZIP above, extract it to a writable folder and run `cossacks-remake.exe`. Select your game directory if prompted. Use the same build for all players. Choose LAN for both local play and internet rooms. Direct internet hosting requires a public IPv4 address and inbound UDP port 7778.

</details>

---

[Сборка и тесты](BUILD.md) · [Выпуск версий](RELEASING.md) · [Лицензия MIT](LICENSE) · [Сторонние компоненты](THIRD-PARTY-NOTICES.txt)

Проект независим от GSC Game World. Права на ресурсы Cossacks 3 принадлежат их владельцам. Ветка `main` может содержать изменения после последнего выпуска.
