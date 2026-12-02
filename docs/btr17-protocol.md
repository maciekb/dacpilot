# FiiO BTR17 (FW v1.28) — Specyfikacja Protokołu Sterowania i Monitoringu

Dokumentacja techniczna transportów i protokołów komunikacyjnych FiiO BTR17 opracowana na podstawie:
1. Analizy obrazu firmware `BTR17_bt_dfu_v1.28.bin` (SHA-256: `37a7c7780110b71dcb9e51b8e2e26412d5c586adadf26f00a38a469b9e81d79d`, Qualcomm QCC518x / ADK build `2026-03-12`).
2. Analizy oficjalnej aplikacji `FiiOControl V4.7.2.apk` (`sc_config_default.db` dla `device_type=35`, `v1.28` oraz `SCCommandBuilder` w `libapp.so:0xbb6608`).
3. Odczytów na żywo i prób wyboru presetów USB na fizycznym urządzeniu **FIIO BTR17** (USB + BLE + SPP).
4. Referencji open-source dla USB HID UAC PEQ (`adithyasource/fiiocontrol-oss/src/libs/devices/fiioBTR17.js`).

> **Uwaga architektoniczna (zweryfikowane na żywo w trybie `PC`):** Fizyczny przełącznik `PC` / `BT` / `PHONE` przełącza tor audio między USB (XMOS UAC 2.0) a Bluetooth Audio (A2DP — w trybie `PC` aktywny kodek to `N/A`), **natomiast kanał sterujący BLE GATT (`BT_GAIA_V3_4`) pozostaje aktywny równolegle z USB!** Dzięki temu w trybie `PC` DacPilot może pracować hybrydowo (**`USB + BLE`**): USB HID obsługuje strumień audio UAC i niezależny **UAC PEQ**, a BLE GATT odczytuje i zapisuje pozostałe parametry urządzenia (głośność, gain, 8 filtrów DAC, bateria, ekran, zasilanie, przyciski).
>
> Na sprawdzonym BTR17 deskryptor HID na macOS zwrócił pusty numer seryjny. W trybie hybrydowym DacPilot odczytał przez BLE baterię, głośność i gain tego modelu przy aktywnym USB. Zgodne numery seryjne pozwalają na automatyczne sterowanie. Gdy któregoś numeru brakuje, aplikacja pokazuje telemetrię jedynego pasującego BTR17 lub prosi o wybór spośród kilku. Pierwsza zmiana ustawień przez BLE wymaga potwierdzenia dla wybranego źródła i sesji USB. CLI przyjmuje zgodę przez `--confirm-ble <ID>` na jedno wywołanie. Sprzeczne numery wykluczają kandydata.

---

## 1. Identyfikacja urządzenia

### Bluetooth (QCC518x / Mora)
* **Nazwa reklamowana:** `FIIO BTR17`
* **BLE Advertisement `manufacturer_data`:** klucz `0x04A5`, wartość `f1 <mac[3..5]> 00 00`
  * Bajt `0xF1` (`241` = `bt_broadcast_code` dla BTR17 w `sc_product_info`).
  * Kolejne 3 bajty to dolne bajty adresu Bluetooth MAC (umożliwia jednoznaczną identyfikację urządzenia na macOS/iOS, gdzie CoreBluetooth ukrywa adres MAC).
* **BLE GATT MTU (zweryfikowane na żywo):** `124` B
* **Tryb połączenia (`connect_mode`):** `2` (`DUAL` — działają jednocześnie **BLE GATT** oraz **BT Classic SPP / RFCOMM**).

### USB (XMOS + UAC 2.0)
* **VID / PID:** `0x2972` / `0x0088` (`GuangZhou FIIO Electronics Co.,Ltd` — `FIIO BTR17`)
* **bcdDevice:** `0x0131`, **USB 2.0 High-Speed (480 Mb/s)**
* **Interfejsy USB:**
  * `0`: UAC 2.0 Audio Control (`Class 1/1`, proto `0x20`)
  * `1`: UAC 2.0 Audio Streaming (`Class 1/2`, proto `0x20`)
  * `2`: USB DFU 1.1 (`Class 0xFE/0x01/0x01`)
  * `3`: `FIIO BTR17 (MQA HID)` (`Class 3`, `UsagePage=0xFF00`, `Usage=0x01`, **Feature Report 64 B**)
  * **`4`: `FIIO BTR17 ` (`Class 3`, 2 endpointy IN + OUT)** — główny interfejs sterujący:
    * **Report ID `0x07`** (`UsagePage=0x01`, `Usage=0x00`): **32 B IN / 32 B OUT** (33 B z bajtem Report ID)
    * **Report ID `0x02`** (`UsagePage=0x0C`, `Usage=0x01`): 6 przycisków Consumer Control (Play/Pause, Next, Prev, Vol+, Vol-, Mute)
* **Brak interfejsu USB CDC (portu szeregowego)** w trybie PC.

---

## 2. Transport Bluetooth — BLE GATT (zalecany) oraz SPP

### 2.1. Usługi BLE GATT (zweryfikowane na żywo)

#### Qualcomm GAIA over BLE (główny kanał sterowania)
* **Service UUID:** `00001100-d102-11e1-9b23-00025b00a5a5`
  * **Command (Write):** `00001101-d102-11e1-9b23-00025b00a5a5` (`props: write`)
  * **Response (Notify/Read):** `00001102-d102-11e1-9b23-00025b00a5a5` (`props: notify, read`) — wymagana subskrypcja CCCD `0x2902`
  * **Data (Notify/Read/WriteNoResp):** `00001103-d102-11e1-9b23-00025b00a5a5` (`props: notify, read, write-without-response`)

#### Standardowe usługi BLE (działają bez protokołu FiiO)
* **Battery Service (`0x180F`):** `0x2A19` (`props: read, notify`) — 1 bajt `0..100%` (zweryfikowano: `0x50` = `80%`).
* **Volume Control Service (`0x1844`, LE Audio):** `0x2B7D` Volume State (`read, notify`), `0x2B7E` Volume Control Point (`write`), `0x2B7F` Volume Flags (`read, notify`).
* **Dodatkowe aktywne usługi LE Audio / Qualcomm:** `0x184D` (MICS), `0x184E` (ASCS), `0x184F` (BASS), `0x1850` (PACS), `0x1853` (CAS), `0x1855` (TMAS), `0x1858` (GMAP), `0xFD92` (Snapdragon Sound), `0000eb10-d102-11e1-9b23-00025b00a5a5`.

### 2.2. Standardowe pluginy Qualcomm GAIA v3 (`Vendor ID = 0x001D`)

BTR17 implementuje **GAIA API v3.1** (zweryfikowane na żywo):

| Feature ID | Wersja | Nazwa | Przykładowe komendy read-only (BLE `1101` → `1102`) |
|---|---|---|---|
| `0x00` | `5` | Core Framework | `00 1d 00 00` → `00 1d 01 00 03 01` (API 3.1)<br>`00 1d 00 01` → lista 6 pluginów (`66 01 0d 01 05 01 06 02 07 01 00 05`)<br>`00 1d 00 04` → `FIIO BTR17`<br>`00 1d 00 07 <feat>` → `RegisterNotification` |
| `0x05` | `1` | Music Processing (EQ) | `00 1d 0a 00` → stan EQ (`01`)<br>`00 1d 0a 01` → presety (`07: 00 01 02 03 08 09 3f`)<br>`00 1d 0a 02` → aktywny preset (`00`)<br>`00 1d 0a 04` → liczba pasm User EQ (`0a` = 10) |
| `0x06` | `2` | Upgrade (OTA/DFU) | Aktualizacja firmware `APPUHDR5` |
| `0x07` | `1` | Handset Service | BT Multipoint (`RegisterNotification` zwraca `00 1d 0e 80 <0|1>`) |
| `0x0D` | `1` | Battery | `00 1d 1a 00` → `00` (local)<br>`00 1d 1a 01 00` → `00 50` (80%) |
| **`0x66`** | **`1`** | **FiiO Custom (`BT_GAIA_V3_4`)** | **Główny protokół FiiO BTR17 (sekcja 2.3)** |

*(Starszy protokół FiiO K9/BTR5 — GAIA v1/v2 `Vendor 0x000A`, komendy `0x04xx` — zwraca `0x01 = NOT_SUPPORTED` i nie jest używany na BTR17).*

### 2.3. Ramkowanie FiiO `BT_GAIA_V3_4` (Feature `0x66`)

Potwierdzone w `SCCommandBuilder` (`libapp.so:0xbb6608`, `0xbb7980`, `0xbb7a90`) oraz zweryfikowane na żywo na BLE i SPP:

#### Wariant BLE (bezpośrednio na charakterystyce `00001101` / `00001102`)
```text
Request:  [0x00, 0x1D, 0xCC] + [cmd_hi, cmd_mid, cmd_lo] + [payload...]
Response: [0x00, 0x1D, 0xCD] + [cmd_hi, cmd_mid, cmd_lo] + [data...]
```
* `cmdId` to 24-bitowy identyfikator zapisany w **Big-Endian** (3 bajty).
* Bit `0x100000` (górna czwórka pierwszego bajtu `cmd_hi`) rozróżnia kierunek:
  * `0x0X .. ..` → **GET** (odczyt)
  * `0x1X .. ..` → **SET** / **ACTION** (zapis / komenda wykonawcza)

#### Wariant SPP / RFCOMM (np. `/dev/cu.FIIOBTR17`, UUID `00001107-d102-11e1-9b23-00025b00a5a5` lub `0x1101`)
Dokładnie ta sama ramka poprzedzona 4-bajtową kopertą GAIA v3 SPP:
```text
SPP Request:  [0xFF, 0x03, 0x00, len(payload) + 2] + [0x00, 0x1D, 0xCC] + [cmd3] + [payload...]
SPP Response: [0xFF, 0x03, flags, len]             + [0x00, 0x1D, 0xCD] + [cmd3] + [data...] (+ opcjonalny 1B checksum jeśli flags & 1)
```

#### Zweryfikowane na żywo wektory testowe (BLE `1101` → `1102`)
| Operacja | Request (hex) | Response (hex) | Interpretacja |
|---|---|---|---|
| GetVersion (`0x000201`) | `00 1d cc 00 02 01` | `00 1d cd 00 02 01 01 1c` | `major=0x01`, `minor=0x1c` → **v1.28** |
| GetBattery (`0x000301`) | `00 1d cc 00 03 01` | `00 1d cd 00 03 01 50` | `0x50` → **80%** |
| GetCodec (`0x080201`) | `00 1d cc 08 02 01` | `00 1d cd 08 02 01 02` | `0x02` → **AAC** |
| GetVolume (`0x020101`) | `00 1d cc 02 01 01` | `00 1d cd 02 01 01 4d` | `0x4d` → **77** |
| GetGain (`0x031001`) | `00 1d cc 03 10 01` | `00 1d cd 03 10 01 00` | `0x00` → **Low Gain** |
| GetFilter (`0x040101`) | `00 1d cc 04 01 01` | `00 1d cd 04 01 01 00` | `0x00` → **Filter 0** |
| GetBrightness (`0x050501`) | `00 1d cc 05 05 01` | `00 1d cd 05 05 01 00` / `04` | Indeks `0..4` → **poziom 1..5 / 5** |
| GetScreenTimeout (`0x050601`) | `00 1d cc 05 06 01` | `00 1d cd 05 06 01 00` / `05` | Indeks `0..5` → **(raw + 1) × 5 s = 5..30 s** |
| GetChannelBalance (`0x020601`) | `00 1d cc 02 06 01` | `00 1d cd 02 06 01 00 00` | 2 B: `[side (0=L/Center, 1=R), mag (0..12)]` → **0 dB** |
| GetDistortionComp (`0x040301`) | `00 1d cc 04 03 01` | `00 1d cd 04 03 01 00 00 00` | 3 B: `[active, h2 (0..5), h3 (0..5)]` → **H2=0, H3=0** |
| GetEqMasterGain (`0x030e01`) | `00 1d cc 03 0e 01` | `00 1d cd 03 0e 01 00 00` | 2 B `i16 BE` (`dB × 10`) → **0.0 dB** |
| GetEqBand (`0x030d01`) | `00 1d cc 03 0d 01 00 0a` | `00 1d cd 03 0d 01 05 05 00 00 03 e8 00 47 00` *(10 ramek)* | Pasmo 5: **1000 Hz, 0.0 dB, Q=0.71, PK** |
| GetDeviceName (`0x080101`) | `00 1d cc 08 01 01` | `ff 0a 46 49 49 4f 20 42 54 52` + `31 37 ff` *(2 ramki)* | UTF-8 (`len=10`) → **`FIIO BTR17`** |
| GetBtCodecsSupported (`0x080401`) | `00 1d cc 08 04 01` | `00 1d cd 08 04 01 2f` | Maska `0x2f` → **aptX Adaptive, AAC, LDAC, aptX, aptX-HD** |

---

## 3. Katalog komend FiiO BTR17 v1.28 (`BT_GAIA_V3_4`)

Źródło: `sc_config_default.db` (`device_type = 35`, `device_version = "1.28"`).

### 3.1. Status i system
| Funkcja | GET | SET / CMD | Format / Wartości |
|---|---|---|---|
| Wersja FW | `0x000201` | — | 2 bajty: `[major, minor]` (np. `01 1c` = `1.28`) |
| Poziom baterii | `0x000301` | — | 1 bajt: `0..100` (%) |
| Aktywny kodek BT | `0x080201` | — | `0`: N/A, `1`: SBC, `2`: AAC, `3`: aptX, `4`: aptX-LL, `5`: aptX-HD, `6`: aptX-Adaptive, `7`: LDAC, `8`: LHDC, `9`: aptX-Lossless, `10`: LC3, `11`: aptX-Lite |
| Nazwa urządzenia BT | `0x080101` | `0x180101` | UTF-8, max 24 B; zweryfikowany odczyt wieloramkowy: `0xFF <total_len> <chunk0>` + `<chunk1> 0xFF` (`"FIIO BTR17"`) |
| Wyłącz urządzenie | — | `0x110201` | Komenda wykonawcza *(nie wysyłać bez potwierdzenia użytkownika)* |
| Reset fabryczny | — | `0x110301` | Komenda wykonawcza *(destrukcyjna)* |
| Wyczyść listę parowań | — | `0x110401` | Komenda wykonawcza *(destrukcyjna)* |

### 3.2. Audio, głośność i DAC
| Funkcja | GET | SET | Format / Wartości |
|---|---|---|---|
| Kroki głośności (`vol_control`) | `0x020b01` | `0x120b01` | `0`: 60 kroków, `1`: 120 kroków |
| Limit głośności (`vol_limit`) | `0x020401` | `0x120401` | `20..60` (lub skalowane do `120` przy 120 krokach), krok `1` |
| Głośność główna (`device_volume`) | `0x020101` | `0x120101` | `0..60` (lub `0..120`), krok `1` |
| Głośność rozmów (`vol_call`) | `0x020201` | `0x120201` | `0..60` (lub `0..120`), krok `1` |
| Głośność komunikatów (`vol_tip`) | `0x020301` | `0x120301` | `0..60` (lub `0..120`), krok `1` |
| Balans kanałów (`channel_balance`) | `0x020601` | `0x120601` | Zweryfikowane na żywo (`GET`): 2 B `[side (0=L/Center, 1=R), mag (0..12)]`, zakres ±12 dB |
| Wzmocnienie (`gain_level`) | `0x031001` | `0x131001` | `0`: Low Gain, `1`: High Gain |
| Filtr DAC (`filter`) | `0x040101` | `0x140101` | `0..7` (8 filtrów ESS: Minimum phase, Apodizing fast, Fast-linear phase, Low ripple fast, Slow-linear phase, Fast-minimum, Slow-minimum, Low Dispersion S) |
| Kompensacja zniekształceń H2/H3 | `0x040301` | `0x140301` | Zweryfikowane na żywo (`GET`): 3 B `[active, h2 (0..5), h3 (0..5)]` |

### 3.3. Bluetooth PEQ (10 pasm)
* Liczba pasm: `10`, zakres wzmocnienia: `-12.0 .. +12.0 dB` (krok `0.1 dB`), typy filtrów: `0 = PK`, `1 = LSC`, `2 = HSC`.
* Mapa presetów (`eqMap`):
  * Fabryczne: `0`: Jazz, `1`: Pop, `2`: Rock, `3`: Dance, `4`: R&B, `5`: Classic, `6`: Hip-Hop
  * Własne: `160..169` (`0xA0..0xA9`) = `USER1..USER10`
  * Bypass: `240` (`0xF0`)

| Funkcja | GET | SET | Uwagi |
|---|---|---|---|
| Włącznik EQ (`eqSwitch`) | `0x030101` | `0x130101` | `0`: OFF, `1`: ON |
| Aktywny preset (`eqPreset`) | `0x030401` | `0x130401` | ID z `eqMap` (`0..6`, `160..169`, `240`) |
| Nazwa presetu (`editEqName`) | `0x030c01` | `0x130c01` | Na BTR17 FW v1.28 `GET` zwraca timeout dla `[0,10]`/`[160,10]` |
| Pasma PEQ (`eqBand`) | `0x030d01` | `0x130d01` | Zweryfikowane na żywo (`GET` + `SET` na `USER1..10`): `GET` z `[start, count]` (np. `[0, 10]`) zwraca 10 ramek po 9 B: `[seq, band_idx, gain_i16_BE, freq_u16_BE, q_u16_BE, type]` (`05 05 00 00 03 e8 00 47 00` = 1000 Hz, 0.0 dB, Q=0.71, PK). Na `Bypass` (`240`) i presetach fabrycznych (`0..6`) `SET` zwraca timeout (presety read-only). |
| Master Gain (`masterGain`) | `0x030e01` | `0x130e01` | Zweryfikowane na żywo: 2 B `i16 BE` (`dB × 10`, np. `00 00` = `0.0 dB`) |
| Reset EQ (`eqResetCmd`) | — | `0x130f01` | Reset bieżącego presetu |

### 3.4. Ekran, zasilanie, przyciski i BT/USB
| Funkcja | GET | SET | Format / Wartości |
|---|---|---|---|
| Jasność ekranu (`brightness`) | `0x050501` | `0x150501` | Indeks `0..4` (poziomy `1..5`, krok `1`; zweryfikowane na żywo: `0x00`=1/5, `0x04`=5/5) |
| Czas wygaszania (`auto_screen_off_time`) | `0x050601` | `0x150601` | Indeks `0..5` w krokach po `5` s (`0`=5 s, `1`=10 s, …, `5`=30 s; zweryfikowane na żywo) |
| Wybudzanie ekranu (`wake_screen_sel`) | `0x050701` | `0x150701` | `0`: dowolny przycisk, `1`: tylko Power |
| Obrót ekranu (`screen_rotation`) | `0x050901` | `0x150901` | `0`: 0° (Default), `1`: 90°, `2`: 180°, `3`: 270° |
| Auto-wyłączanie (`power_save_mode`) | `0x060101` | `0x160101` | `0` (OFF) .. `30` min, krok `1` |
| Przyciski na zablokowanym ekranie | `0x060901` | `0x160901` | `0`: OFF, `1`: ON |
| Funkcja `Prev` (1× / 2×) | `0x060a01` / `0x060b01` | `0x160a01` / `0x160b01` | 1×: `0`=Vol+, `1`=Prev, `3`=Switch EQ · 2×: `0`=Vol+, `1`=Prev, `2`=Switch EQ |
| Funkcja `Next` (1× / 2×) | `0x060c01` / `0x060d01` | `0x160c01` / `0x160d01` | `0`=Vol-, `1`=Next, `2`=Switch EQ |
| Pokrętło (2× klik) (`wheel_double_function`) | `0x060e01` | `0x160e01` | `0`: domyślne, `1`: Next song |
| Ochrona ładowania (`charge_protection`) | `0x070301` | `0x170301` | `0`: OFF, `1`: ON |
| Wybór kodeków BT (`bt_encode_choose_title`) | `0x080301` | `0x180301` | Bitmaska (wspierane: `0x080401`): `1`=aptX Adaptive, `2`=AAC, `4`=LDAC, `8`=aptX, `16`=aptX LL, `32`=aptX HD, `64`=LHDC |
| BT Multipoint (`bt_multiply_title`) | `0x080a01` | `0x180a01` | `0`: OFF, `1`: ON |
| Tryb samochodowy (`car_mode`) | `0x0a0101` | `0x1a0101` | `0`: OFF, `1`: ON |
| Tryb UAC (`uac`) | `0x0a0201` | `0x1a0201` | `0`: UAC 1.0, `1`: UAC 2.0 |

---

## 4. Transport USB — HID Report ID `0x07` (UAC PEQ)

Interfejs 4 (`VID=0x2972`, `PID=0x0088`, `UsagePage=0x01`, `Usage=0x00`), raporty 32 B payload + 1 B Report ID (`0x07`).
*(Odczyty i wybór presetów zweryfikowane na BTR17 w trybie PC, zestawione z `sc_config_default.db` dla KA15/QX13 i `fiiocontrol-oss`).*

> **Ważne zachowanie sprzętowe (seen na żywo):**
> * macOS udostępnia dwie kolekcje HID dla interfejsu 4. Wybierz `UsagePage=0x01` i `Usage=0x00`. W Linux `hidraw` użyj numeru interfejsu 4, jeśli `UsagePage=0x00`.
> * Przed/pomiędzy właściwymi odpowiedziami `07 bb 0b ...` BTR17 wysyła puste pakiety `07 00 00 ...` — klient HID musi je pomijać i czytać w pętli aż do właściwej ramki z nagłówkiem `0xBB 0x0B`.
> * Komendy spoza UAC PEQ (`0x01`–`0x10`, np. głośność, gain, filtr, jasność) zwracają po USB HID puste wartości `0x00` (nie są przekazywane z QCC5181 przez XMOS). Pełna telemetria i sterowanie systemowe działa przez BLE, natomiast USB HID służy do **UAC PEQ**.
> * Numer presetu i stan EQ są niezależne. Na FW v1.28 sprawdzono zapis i odczyt `CMD 22` dla wszystkich siedmiu presetów fabrycznych oraz Bypass. Jazz (`0`) zwrócił dla pierwszego pasma 32 Hz / 0 dB i preamp −6 dB, a Rock (`2`) 32 Hz / +3,4 dB i preamp −6 dB. Bypass (`240`) zwrócił płaskie pasmo i preamp 0 dB.
> * Przy wyłączonym EQ `CMD 22` nadal pozwala odczytać i zmienić wybrany slot. DSP odpowiada na odczyt preampu (`CMD 23`) lub pasma (`CMD 21`) przy włączonym EQ. W stanie OFF oba odczyty podczas próby pozostały bez odpowiedzi. Samo `GET 26 = 0` wystąpiło również przy aktywnym Jazz i Rock.
> * W próbie `SET 26 [0]` wyłączył EQ i spowodował ponowne zgłoszenie urządzenia USB. Po `SET 26 [1]` DSP nadal nie odpowiadał. Wybranie Jazz w menu urządzenia przywróciło odpowiedzi. DacPilot pozostawia włączanie i wyłączanie EQ w menu BTR17. Aplikacja wybiera presety przez USB HID.

### Format ramki (payload 32 B po bajcie `0x07`)
* **GET (odczyt):** `[0xBB, 0x0B, 0x00, 0x00, CMD, LEN, PAYLOAD..., 0x00, 0xEE]` (dopełnione zerami do 32 B)
* **SET (zapis):** `[0xAA, 0x0A, 0x00, 0x00, CMD, LEN, PAYLOAD..., 0x00, 0xEE]`

| CMD | Kierunek | Payload / Odpowiedź na żywo | Opis |
|---|---|---|---|
| `21` (`0x15`) | GET / SET | GET: `[bandIdx]` · SET/RSP: `[bandIdx, gain_i16_BE, freq_u16_BE, q_u16_BE, type]` (`LEN=8`) | Pasma PEQ (`gain = dB*10`, `freq = Hz`, `Q = Q*100`, `type = 0:PK, 1:LSC, 2:HSC`) |
| `22` (`0x16`) | GET / SET | Zweryfikowane na żywo: `07 bb 0b 00 00 16 01 00 00 ee` → `0x00` | Wybrany preset UAC PEQ. `0..6`: Jazz, Pop, Rock, Dance, R&B, Classic, Hip-Hop. `160..169`: USER1..10. `240`: Bypass. |
| `23` (`0x17`) | GET / SET | `[gain_hi, gain_lo]` (`LEN=2`, i16 BE = `dB * 10`) | Master Gain UAC PEQ (`-24.0..+12.0 dB`) |
| `24` (`0x18`) | GET | Zweryfikowane na żywo: `07 bb 0b 00 00 18 01 0a 00 ee` → **`10`** | Liczba pasm UAC PEQ (`0x0A` = 10) |
| `25` (`0x19`) | SET | `[slot]` (`LEN=1`), USER1–USER10 = `0xA0..0xA9` | Request storage of the addressed USER slot. On a BTR17 running firmware 1.28, USER10 retained its −9.0 dB preamp and all ten bands after an explicit save and a full power cycle. [Hardware readbacks](https://github.com/maciekb/dacpilot/issues/23#issuecomment-7344999743) |
| `26` (`0x1A`) | GET / SET | `[0]` lub `[1]` | Pole `eqSwitch`. Ograniczenie odczytu na BTR17 opisano powyżej. |

---

## 5. Elementy otwarte / do weryfikacji przy zapisie i na kolejnych modelach
1. Zapis `SET` na żywym BTR17 v1.28 dla pozostałych komend wielobajtowych zweryfikowanych dotąd przez `GET`: `0x120601` (`channel_balance`), `0x140301` (`distortion_compensation`) oraz `0x180101` (`device_name`). (`0x130d01` `eqBand` zweryfikowane na żywo na slotach `USER1..10`.)
2. `0x030c01` (`editEqName`) zwraca timeout dla payloadów `[]`, `[160]`, `[0, 10]`, `[160, 10]`, `[0, 1]` na BTR17 FW v1.28 — jeśli firmware obsługuje własne nazwy presetów, wymaga innego argumentu.
3. Weryfikacja sprzętowa pozostałych rodzin zarejestrowanych w `DriverRegistry` (`BT_GAIA_V3_1`, czyste dongle FiiO USB HID `KA17`/`KA15`/`QX13`/`JA11`, starsze GAIA v1/v2 `K9`/`BTA30 Pro`/`BTR5`, `Qudelix-5K`) — w tym dokładnych map `VID/PID` i kodów komend.
*(Odczyt próbkowania i głębi bitowej w trybie USB został rozwiązany przez OS Audio API w `crates/dacpilot-transport/src/os_audio.rs`: CoreAudio / WASAPI / ALSA).*
