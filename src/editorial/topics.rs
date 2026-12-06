pub(super) const RULES: &[(&str, &str)] = &[
    (
        "Pierwsza pomoc i zdarzenia",
        r"wyziębion|krwawi|oparze|defibryl|pogotow|udzielić pomocy|poszkodowan|pierwszej pomocy|ratowni|ratunkow|resuscyt|oddech|krwot|opatrun|wypadku|rany|reanim|nieprzytom|reaguje na głos",
    ),
    ("Przejazdy kolejowe", r"kolejow|zapór|półzap|pociąg|rogatk"),
    (
        "Pasażerowie i ładunek",
        r"ładun|pasażer|fotelik|dziec|bagaż|urządzeni[eu] przytrzymuj|pasów bezpieczeństwa|pasy bezpieczeństwa",
    ),
    (
        "Światła i widoczność",
        r"pole widzenia|pola widzenia|ostrość widzenia|świat[łel].*(drogow|mijania|przeciwmg|pozycyjn|awaryjn|dziennej)|mgł|widocznoś|oślep|reflektor",
    ),
    (
        "Manewry",
        r"skrę[ct]|zmien.{1,14}pas ruchu|zajmowa.{1,12}pas|wyprzedz|wymija|omija|cofa|zawra|zawró|zmian.{1,4} pasa|zmienić pas|włącz[aeć].{0,6}się do ruchu",
    ),
    (
        "Piesi i rowerzyści",
        r"piesz|piesi|rower|hulajnog|białą lask|urządzeni.{1,3} transportu osobistego",
    ),
    (
        "Skrzyżowania i pierwszeństwo",
        r"pierwszeństw|skrzyżowani|rondzie|rondo|drog.{1,3} podporządkowan",
    ),
    (
        "Sygnalizacja i kierowanie ruchem",
        r"sygnał.{0,24}(zielon|czerwon|żółt)|sygnalizator|sygnalizac|sygnał.{0,12}świetl|kierując.{1,4} ruchem|policjant.{0,25}ruchem",
    ),
    (
        "Zatrzymanie i postój",
        r"zatrzymać się na|zatrzymać pojazd na|zatrzymać samochód na|postój|postoju|postoj|parkow|zatrzyman.{0,14}pojazdu|unieruchomi",
    ),
    (
        "Prędkość, odstęp i hamowanie",
        r"prędkoś|odstęp|hamowa|zaham|drog.{1,3} zatrzymania",
    ),
    (
        "Oznakowanie poziome",
        r"lini[aeięą].{0,20}(ciągł|przerywan|warunkow)|oznakowani.{0,4}poziom|znak.{0,4}poziom|strzałk.{0,15}pasie",
    ),
    (
        "Znaki drogowe",
        r"znak.{0,18}(drogow|ostrzeg|inform|nakaz|zakaz)|tym znakiem|ten znak|znakiem|znaku|tabliczk",
    ),
    ("Autostrady i tunele", r"autostrad|ekspresow|tunel"),
    ("Tramwaje", r"tramwaj|szynow"),
    (
        "Stan techniczny i wyposażenie",
        r"usterk|awari|wyposażeni|kontrolka|lampk.{1,12}kontroln|lusterk|technicz|kierunkowskaz|olej|ogumieni|bieżnik|opon|abs\b|asr\b|esp\b|poduszk|sprzęgł|hamulc|gaśnic|silnik|płynu|amortyzator",
    ),
    (
        "Pogoda i przyczepność",
        r"deszcz|śnieg|śnież|ślisk|poślizg|oblodz|gołoled|kałuż|kolein|łańcuch.{1,10}przeciwślizg",
    ),
    (
        "Technika kierowania",
        r"ruszy[ćł]|rusza[nć]|rozpędz|bieg.{0,20}jazd|fotel kier|obserwować drogę",
    ),
    (
        "Holowanie i przyczepy",
        r"holowa|przyczep[ęay]|ciągnięci|ciągnąć",
    ),
    ("Ekonomiczna jazda", r"ekonom|ekolog|zużyci.{0,8}paliwa"),
    (
        "Obowiązki i uprawnienia kierowcy",
        r"właściciel|właściciela|ewidencji pojazd|dokument|praw[oa] jazdy|alkohol|nietrzeź|narkoty|kontrol.{1,3} drogow|uprawnie|rejestracyjn|policjant|kierowania pojazdami|ubezpieczen",
    ),
];
