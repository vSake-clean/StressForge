# StressForge

**Polski** | [English](README.en.md)

Aplikacja na komputer (Rust) do sprawdzania, ile wytrzyma model 3D, zanim pęknie.

## Zrzuty ekranu

![StressForge](docs/screenshot.png)

## Uruchomienie

```bash
cargo run --release
```

Gotowy program po kompilacji: `target/release/stressforge`.

## Jak używać

1. **Części**: wczytaj STL/OBJ (przycisk lub przeciągnij plik na okno) albo dodaj prostopadłościan/walec.
   Ustaw pozycję, obrót, materiał i wypełnienie wydruku. *Shift+przeciąganie* przesuwa część poziomo,
   *Ctrl+przeciąganie* pionowo, „Połóż / opuść” opuszcza część, aż oprze się o inną lub o podłogę.
2. **Połączenia**: stykające się części mogą być *sklejone*, *położone* (tylko docisk i tarcie)
   albo niepołączone. „Dodaj wkręt” łączy części wkrętem w klikniętym miejscu.
   **Kliknięcie w otwór** dopasowuje wkręt do jego środka i średnicy, a długość ustawia na głębokość
   otworu plus 15 mm w część pod spodem. Połączenie przenosi wtedy łeb dociskający brzeg otworu.
3. **Mocowanie**: „Leży na podłodze”, „Przykręcony do ściany” (kliknij powierzchnię przylegającą do
   ściany, potem miejsca wkrętów), „Przyklejony do ściany”, „Oparty o ścianę”. Ściana i podłoga są
   niezniszczalne. Jeśli model ma otwory na wkręty, kliknij w otwór (albo przez niego w ścianę),
   a wkręt sam się w nim ustawi. Średnicę wkrętu i łba można zmienić na liście.
4. **Obciążenia**: kliknij w model, ustaw kilogramy i kierunek (jak grawitacja, docisk, ciągnięcie, osie).
   Można włączyć ciężar własny modelu i zmienić kierunek grawitacji.
5. **Test**: „Uruchom test wytrzymałości” pokazuje, przy jakim obciążeniu model pęknie, i współczynnik
   bezpieczeństwa. Mapa kolorów pokazuje wytężenie. „Animuj aż do pęknięcia” zwiększa obciążenie
   do wartości niszczącej, a potem model pęka: szczelina biegnie prostopadle do największego naprężenia,
   a kawałek, który traci połączenie z mocowaniem, odpada razem z odłamkami.
6. **Po pęknięciu**: „Symuluj dalej po pęknięciu” usuwa szczelinę i odłamane kawałki, a resztę liczy od nowa,
   aż obciążenie spadnie albo model oderwie się od mocowania. Widać, czy model pęka lawinowo, czy po pierwszym
   pęknięciu trzyma jeszcze więcej. „Animuj całe niszczenie” odtwarza wszystkie etapy po kolei.
7. **Wzmocnienie**: „Wzmocnij miejsce pęknięcia” dokleja filament (warstwę o zadanej grubości) tam, gdzie model
   jest przeciążony, i od razu liczy test od nowa. „Wzmacniaj aż do celu” powtarza to, aż model wytrzyma
   zadane kilogramy. Filament omija ścianę, otwory na wkręty i miejsce obciążenia. Narzędzie „Filament”
   (pędzel) dokleja łatę w klikniętym miejscu. „Cofnij” usuwa ostatnie wzmocnienie, a „Eksportuj model
   do druku (STL)” zapisuje model razem z dodanym filamentem.
   Przełącznik „Gładkie powierzchnie” wygładza filament i odchudzony kształt (zamiast schodków z wokseli).
8. **Odchudzanie**: „Odchudź model” krok po kroku usuwa materiał tam, gdzie prawie nie pracuje (od strony
   powierzchni, bez wąskich rowków i zamkniętych pustek), i za każdym razem liczy test od nowa. Kończy, gdy
   model trzymałby mniej niż zadany procent wytrzymałości albo ubyło już maksimum materiału. Mocowania,
   otwory na wkręty i miejsca obciążeń zostają nietknięte. Kształt jest odbudowywany z wokseli
   (do druku najlepiej z dokładnością „Dokładna”); „Przywróć kształt” cofa zmianę.
9. **Porównanie materiałów**: ile wytrzyma ten sam model z każdego materiału z listy (kliknięcie zmienia materiał).

Materiały: ponad 30 pozycji (PLA, PETG, ABS, ASA, PC, nylony, wersje z włóknem węglowym, TPU, PEEK, żywice,
aluminium, stale, mosiądz, tytan, drewno, MDF) oraz „Własny materiał” z dowolnymi parametrami.
Dla wydruków FDM można ustawić **kierunek warstw** i siłę połączenia między warstwami - wydruk rozciągany
w poprzek warstw pęka wcześniej i wzdłuż warstwy (rozwarstwienie).

„Zapisz raport” zapisuje podsumowanie testu do pliku tekstowego.

Sterowanie widokiem: LPM obraca, PPM/ŚPM przesuwa, kółko przybliża, Esc anuluje narzędzie, Delete usuwa część.

## Jak to liczy

- Model jest dzielony na woksele (sześcienne elementy skończone z modami niekompatybilnymi,
  dzięki czemu dobrze liczą zginanie).
- Kontakt (położenie na podłodze, opieranie o ścianę, części położone na sobie) działa tylko na docisk.
- Solver: gradienty sprzężone z prekondycjonerem multigrid.
- Kryterium pęknięcia: naprężenie zredukowane Hubera-Misesa ≥ wytrzymałość materiału; przy włączonych
  warstwach także rozciąganie w poprzek warstw ≥ wytrzymałość między warstwami.

Wynik to szacunek inżynierski (liniowa sprężystość). Jeśli nie ustawisz warstw wydruku, przyjmij zapas około ×2.

Testy: `cargo test --release` (belka wspornikowa porównana z wynikiem analitycznym, hak i jego dalsze
pękanie, stos części, warstwy wydruku, wzmacnianie filamentem, odchudzanie, gładkie siatki, otwory na wkręty).
