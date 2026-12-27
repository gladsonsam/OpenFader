part of 'controller.dart';

enum EditTab {
  strips('Strips'),
  channels('Channels'),
  pages('Pages'),
  bars('Bars'),
  buttons('Buttons');

  final String label;
  const EditTab(this.label);
}

/// The change that led to [setup] was made on page [from] and left [page] open.
/// [size] is the one that was changed.
typedef _EditState = ({
  MixerSetup setup,
  String from,
  String page,
  PageSize? size,
});

/// What an edit was opened at: a row of one strip, a key of the bars, or an own
/// button by its id.
typedef EditSpot = ({
  String? channel,
  StripElement? row,
  BarItem? key,
  String? button,
});

/// Edit mode of the mixer. Every change makes a new [MixerSetup]; undo and
/// redo walk the list of them. Nothing here is sent to the mixer, and nothing
/// is saved before [done].
class LayoutEdit {
  LayoutEdit._(this._mixer);
  final MixerController _mixer;

  /// Kept after Done, so an earlier edit can still be undone.
  List<_EditState> _states = const [];
  int _at = 0;
  String? _scope;
  bool _active = false;
  static const _limit = 200;

  ({List<_EditState> states, int at, String page})? _start;
  EditTab? tab;

  /// The part of the panel that was open last.
  EditTab lastTab = EditTab.strips;

  /// The kind of piece that is added next.
  PieceKind pieceKind = PieceKind.strip;

  /// Strip changes go to the open page only, or to every page.
  bool pageOnly = true;

  /// The type of strip being changed. Null changes all of them.
  StripKind? kind;

  bool get active => _active;

  /// While a button is placed, undo goes back to where that began and not
  /// further. A step from before can be on another page.
  bool get canUndo =>
      _active && (holding || _at > (pointing ? _pointStart?.at ?? 0 : 0));
  bool get canRedo =>
      _active && !holding && !pointing && _at + 1 < _states.length;
  MixerSetup? get _draft => _active ? _states[_at].setup : null;

  String? get _heldScope => _active ? _scope : null;

  MixerSetup get _setup =>
      _draft ?? PrefsService.instance.layoutOf(_mixer.mixerScope);
  MixerLayer get page => _mixer.activeLayer;

  ({List<_EditState> states, int at, VoidCallback ended})? _held;
  bool _trying = false;

  /// Whether a drag is changing the layout now.
  bool get holding => _held != null;

  /// Begin a drag. Until [release] or [revert], only [attempt] can change the
  /// layout, and all of it is one step. [ended] is called however it ends.
  bool hold(VoidCallback ended) {
    if (!_active || holding) return false;
    _held = (states: _states, at: _at, ended: ended);
    return true;
  }

  /// Show [change] as made to the layout from before the drag. Without one,
  /// show that layout.
  void attempt([VoidCallback? change]) {
    final held = _held;
    if (held == null) return;
    _states = held.states;
    _at = held.at;
    _trying = true;
    change?.call();
    _trying = false;
    _mixer._layersChanged();
  }

  /// Keep what the last attempt shows.
  void release() {
    final held = _held;
    if (held == null) return;
    if (_setup.encode() == held.states[held.at].setup.encode()) {
      _states = held.states;
      _at = held.at;
    }
    _endHold();
  }

  /// Put the layout back as it was before the drag.
  void revert() {
    final held = _held;
    if (held == null) return;
    _states = held.states;
    _at = held.at;
    _endHold();
  }

  void _endHold() {
    final held = _held;
    _held = null;
    held?.ended();
    if (held != null) _mixer._layersChanged();
  }

  /// Without a tab a narrow window starts with only the strips.
  void begin([EditTab? open]) {
    if (_active || _mixer._disposed) return;
    _spot = null;
    _picked = null;
    _atPiece = null;
    _mixer.endSpill();
    _mixer.endGain();
    _mixer.choice.stop();
    _mixer.midi.release();
    final prefs = PrefsService.instance;
    final scope = _mixer.mixerScope;
    if (_states.isEmpty ||
        _scope != scope ||
        _states[_at].setup.encode() != prefs.layoutOf(scope).encode()) {
      final page = _mixer.selectionKey;
      _states = [
        (setup: prefs.layoutOf(scope), from: page, page: page, size: null),
      ];
      _at = 0;
    }
    _scope = scope;
    _size = null;
    _start = (states: _states, at: _at, page: _mixer.selectionKey);
    tab = open;
    lastTab = open ?? lastTab;
    _active = true;
    _mixer._layersChanged();
  }

  EditSpot? _spot;

  /// Begin with the tools of [row] on the strip [channel].
  void beginAtRow(MixerChannel channel, StripElement row) {
    // The main strip has no place of its own to change.
    if (channel.master && row == StripElement.nameplate) {
      begin(EditTab.strips);
      if (_active) target(kind: StripKind.main);
      return;
    }
    if (row == StripElement.buttons) {
      final button = buttonsAt((
        sidebar: false,
        strip: channel.key,
      )).firstOrNull;
      if (button != null) return beginAtButton(button.id);
    }
    begin();
    if (!_active) return;
    _spot = (channel: channel.key, row: row, key: null, button: null);
  }

  void beginAtKey(BarItem key) {
    begin(EditTab.bars);
    if (!_active) return;
    _spot = (channel: null, row: null, key: key, button: null);
  }

  /// For a button that is not a piece of its page.
  void beginAtButton(String id) {
    begin(EditTab.buttons);
    if (!_active) return;
    _spot = (channel: null, row: null, key: null, button: id);
  }

  int? _atPiece;

  /// The piece of its page this edit was opened at, by its place in the
  /// layout. It calls [arriveAtPiece] once it is on screen.
  int? get openPiece => _active ? _atPiece : null;
  bool arriveAtPiece(int index) {
    if (openPiece != index) return false;
    _atPiece = null;
    return true;
  }

  void beginAtPiece(PagePiece piece) {
    final at = _mixer.pageLayout?.tiles.indexOf(piece) ?? -1;
    if (at < 0) return;
    begin();
    if (_active) _atPiece = at;
  }

  /// Begin with [piece] as a new one on the open page.
  void beginWithPiece(PagePiece piece) {
    begin();
    if (!_active) return;
    final screen = _mixer.pageScreens[page.id] ?? 0;
    if (addPiece(piece, from: screen) == null) return;
    _atPiece = _mixer.pageLayout!.tiles.length - 1;
  }

  Future<void> beginAtPage(String key) async {
    await _mixer.openPage(key);
    begin(EditTab.pages);
  }

  /// Whether the edit was opened at [spot]. The part itself then calls
  /// [arrive], once it is on screen.
  bool isAt(EditSpot spot) => _spot == spot;
  bool arrive(EditSpot spot) {
    if (_spot != spot || !_active) return false;
    _spot = null;
    return true;
  }

  /// The same for a strip that is a piece of its page.
  bool isAtStrip(String key) => _spot != null && _spot!.channel == key;
  bool arriveAtStrip(String key) => isAtStrip(key) && arrive(_spot!);

  void open(EditTab? next) {
    // A drag in the panel needs what it began on.
    if (holding) return;
    _pointing = null;
    _spot = null;
    _atPiece = null;
    // What is in the panel changes the size of this window.
    if (next != null && looking) _size = null;
    tab = next;
    lastTab = next ?? lastTab;
    _mixer._editChanged();
  }

  void target({bool? pageOnly, required StripKind? kind}) {
    this.pageOnly = pageOnly ?? this.pageOnly;
    this.kind = kind;
    _picked = null;
    _mixer._editChanged();
  }

  bool _saving = false;

  ({String page, Set<String> keys})? _picked;

  /// Whether strip changes go to single channels of the open page. A strip that
  /// is a piece of its page has none. Elsewhere the strips do not show which
  /// are chosen, and a change goes to the strip that is touched.
  bool get picking =>
      _active &&
      tab == EditTab.strips &&
      _picked?.page == _mixer.selectionKey &&
      _mixer.pageLayout == null;

  /// Those channels, by the key of their strip.
  Set<String> get picked {
    if (!picking) return const {};
    final here = {...pageKeys, ..._mixer.surface.pins};
    return {
      for (final key in _picked!.keys)
        if (here.contains(key)) key,
    };
  }

  /// Change single channels, those of [keys] to begin with.
  void pick([Set<String> keys = const {}]) {
    _picked = (page: _mixer.selectionKey, keys: keys);
    kind = null;
    _mixer._editChanged();
  }

  void togglePicked(String key) {
    if (!picking) return;
    final keys = picked;
    pick(keys.contains(key) ? ({...keys}..remove(key)) : {...keys, key});
  }

  /// Whether a chosen channel has parts of its own.
  bool get pickedDiffer => picked.any(page.channelStrips.containsKey);

  /// The chosen channels show what their page does again.
  void sameAsPage() {
    final keys = {for (final key in picked) ..._withPeer(key)};
    _putPage(
      page.copyWith(
        channelStrips: {...page.channelStrips}
          ..removeWhere((key, _) => keys.contains(key)),
      ),
    );
  }

  void _putChannelStrips(
    Iterable<String> keys,
    StripLayout Function(StripKind, StripLayout) change,
  ) {
    final strips = {...page.channelStrips};
    for (final key in keys) {
      final kind = _kindOfKey(key);
      final all = _mixer.stripLayout(kind);
      final next = all.withParts(change(kind, _mixer._layoutFor(key, kind)));
      for (final member in _withPeer(key)) {
        if (next == all) {
          strips.remove(member);
        } else {
          strips[member] = next;
        }
      }
    }
    _putPage(page.copyWith(channelStrips: strips));
  }

  /// Take [row] off the strip that was touched, where that has its own parts,
  /// or off the chosen strips.
  void hideRow(MixerChannel channel, StripElement row) {
    StripLayout hide(StripLayout layout) => layout.withVisibility(row, false);
    if (_mixer._ownStrips.channels.containsKey(channel.key)) {
      _putChannelStrips([channel.key], (_, layout) => hide(layout));
    } else {
      strips(hide);
    }
  }

  Future<void> done() async {
    release();
    if (!_active || _saving) return;
    _pointing = null;
    if (changed) {
      final scope = _mixer.mixerScope;
      _saving = true;
      try {
        await PrefsService.instance.keepPreviousLayout(scope);
        // Another mixer answered meanwhile, and the edit is gone.
        if (!_active || _scope != scope) return;
        await PrefsService.instance.saveLayout(_setup, scope);
      } finally {
        _saving = false;
      }
    }
    _active = false;
    _start = null;
    _mixer._layersChanged();
  }

  /// Whether cancelling would lose something.
  bool get changed {
    final start = _start;
    if (start == null) return false;
    final before = start.states[start.at].setup;
    return !identical(_setup, before) && _setup.encode() != before.encode();
  }

  void cancel() {
    // It is being saved already.
    if (_saving) return;
    revert();
    final start = _start;
    if (!_active || start == null) return;
    _pointing = null;
    _states = start.states;
    _at = start.at;
    _start = null;
    // Still an edit here, so the page returns without opening a channel.
    _show(start.page);
    _active = false;
    _mixer._layersChanged();
  }

  void _clear() {
    _picked = null;
    _spot = null;
    _atPiece = null;
    final held = _held;
    _held = null;
    _pointing = null;
    _states = const [];
    _at = 0;
    _start = null;
    _active = false;
    held?.ended();
  }

  /// Another window saved a layout. An edit without a change goes on from it,
  /// so that saving a first change does not bring back a deleted page.
  void _checkSaved() {
    final start = _start;
    if (!_active ||
        start == null ||
        holding ||
        changed ||
        _scope != _mixer.mixerScope) {
      return;
    }
    final saved = PrefsService.instance.layoutOf(_mixer.mixerScope);
    if (identical(saved, _setup) || saved.encode() == _setup.encode()) return;
    final page = _mixer.selectionKey;
    _states = [(setup: saved, from: page, page: page, size: null)];
    _at = 0;
    _start = (states: _states, at: 0, page: page);
    if (!pointing) return;
    // The page the button was for can be gone.
    if (_mixer.pages.any((entry) => entry.key == page)) {
      _pointStart = (states: _states, at: 0);
    } else {
      _pointing = null;
    }
  }

  /// Another mixer has its own pages. Leave the edit instead of applying it.
  /// The same one can come back after a lost connection.
  void _checkMixer() {
    if (!_mixer.store.mixerIdentified) return;
    if (_scope != null && _scope != _mixer.mixerScope) {
      if (_active && changed) {
        _mixer.store.showControlNotice(
          'Another mixer is open. The layout changes were not saved.',
        );
      }
      _clear();
      _scope = null;
    }
  }

  void _apply(MixerSetup next, {String? page}) {
    if (!_active || holding && !_trying) return;
    final from = _mixer.selectionKey;
    // Undo never has a step that changes nothing. A drag checks at its end.
    if (!_trying &&
        (page ?? from) == from &&
        next.encode() == _setup.encode()) {
      return;
    }
    final held = _held;
    final before = (held?.states ?? _states).take((held?.at ?? _at) + 1);
    final states = [
      ...before,
      (
        setup: next,
        from: from,
        page: page ?? from,
        size: _mixer.pageLayout == null ? null : size,
      ),
    ];
    if (states.length > _limit) states.removeAt(0);
    _states = states;
    _at = states.length - 1;
    if (page != null) _show(page);
    if (!_trying) _mixer._layersChanged();
  }

  void undo() {
    if (!canUndo) return;
    if (holding) return revert();
    final (:from, :size, page: _, setup: _) = _states[_at];
    _at--;
    _turnTo(size);
    _show(from);
    _mixer._layersChanged();
  }

  void redo() {
    if (!canRedo) return;
    _at++;
    _turnTo(_states[_at].size);
    _show(_states[_at].page);
    _mixer._layersChanged();
  }

  void _show(String key) {
    final keys = [for (final page in _mixer.pages) page.key];
    final next = keys.contains(key)
        ? key
        : _states.isNotEmpty && keys.contains(_states[_at].page)
        ? _states[_at].page
        : keys.firstOrNull;
    if (next != null) unawaited(_mixer.openPage(next));
  }

  // --- strips ---------------------------------------------------------------

  final _noRoom = <StripKind, Set<Object>>{};

  /// A strip on screen left out [parts] (rows and previews) for lack of
  /// height. Told while strips are laid out, so the panel follows later.
  void report(StripKind kind, Set<Object> parts) {
    if (setEquals(_noRoom[kind] ?? const {}, parts)) return;
    _noRoom[kind] = parts;
    if (_reporting) return;
    _reporting = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _reporting = false;
      if (_active) _mixer._editChanged();
    });
  }

  bool _reporting = false;

  /// Whether a part that is on does not fit in the window now.
  bool hasNoRoom(Object part) =>
      _kinds.any((kind) => _noRoom[kind]?.contains(part) == true);

  Iterable<StripKind> get _kinds {
    final of = {for (final key in picked) _kindOfKey(key)};
    if (of.isNotEmpty) return StripKind.values.where(of.contains);
    return kind == null ? StripKind.values : [kind!];
  }

  /// The layout shown in the panel for the chosen type of strip.
  StripLayout get layout => _shownOf(_kinds.first);

  /// That of the first chosen channel of [kind], or of the page.
  StripLayout _shownOf(StripKind kind) {
    for (final key in picked) {
      if (_kindOfKey(key) == kind) return _mixer._layoutFor(key, kind);
    }
    return _mixer.stripLayout(kind);
  }

  /// Whether the chosen types do not all look the same now.
  bool get mixed => _kinds.any((kind) => _shownOf(kind) != layout);

  void strips(StripLayout Function(StripLayout) change) =>
      _stripsOf((_, layout) => change(layout));

  void _stripsOf(StripLayout Function(StripKind, StripLayout) change) {
    if (picking) return _putChannelStrips(picked, change);
    final changed = {
      for (final kind in _kinds) kind: change(kind, _mixer.stripLayout(kind)),
    };
    final page = this.page;
    if (pageOnly) {
      _putPage(page.copyWith(strips: {...page.strips, ...changed}));
      return;
    }
    _putPage(
      page.copyWith(
        strips: {...page.strips}
          ..removeWhere((kind, _) => changed.containsKey(kind)),
      ),
      from: _setup.copyWith(strips: {..._setup.strips, ...changed}),
    );
  }

  List<SavedStrips> get savedStrips => _setup.looksFor(_mixer.mixerScope);

  /// Saves the rows of the chosen types, over those in [replaced] if there is
  /// one. Its other types stay.
  void saveStrips(String name, {SavedStrips? replaced}) {
    final next = SavedStrips(name, {
      ...?replaced?.strips,
      for (final kind in _kinds) kind: _shownOf(kind),
    });
    _apply(
      _setup.withLooks(_mixer.mixerScope, [
        for (final saved in savedStrips)
          if (identical(saved, replaced)) next else saved,
        if (replaced == null) next,
      ]),
    );
  }

  void useStrips(SavedStrips saved) => _stripsOf((kind, _) => saved.layout(kind));

  void deleteStrips(SavedStrips saved) => _apply(
    _setup.withLooks(_mixer.mixerScope, [...savedStrips]..remove(saved)),
  );

  /// Show the send to a mix, or not. Without any left, the row goes.
  void toggleSend(String key) {
    final shown = [for (final send in _mixer.stripSends(layout)) send.key];
    strips((layout) {
      final sends = shown.contains(key)
          ? ([...shown]..remove(key))
          : [...shown, key];
      return sends.isEmpty
          ? layout.withVisibility(StripElement.sends, false)
          : layout.copyWith(sends: sends);
    });
  }

  /// Give every page the strips of this one.
  void useEverywhere() {
    final strips = {
      for (final kind in StripKind.values) kind: _mixer.stripLayout(kind),
    };
    _apply(
      _setup.copyWith(
        strips: strips,
        pages: [
          for (final page in _setup.pages)
            page.scope == null || page.scope == _mixer.mixerScope
                ? page.copyWith(strips: const {})
                : page,
        ],
      ),
    );
  }

  void clearPageStrips() => _putPage(
    page.copyWith(strips: const {}, channelStrips: const {}, width: 0),
  );

  /// Width in points. 0 is automatic.
  void setWidth(int width) {
    if (pageOnly) {
      _putPage(page.copyWith(width: width));
    } else {
      final scope = _mixer.mixerScope;
      _putPage(
        page.copyWith(width: 0),
        from: _setup.withSurface(scope, _mixer.surface.copyWith(width: width)),
      );
    }
  }

  void automaticSizes() {
    if (!hold(() {})) return;
    attempt(() {
      setWidth(0);
      strips(
        (layout) => layout.copyWith(
          sizes: const {},
          faderWeight: StripLayout.defaultFaderWeight,
        ),
      );
    });
    release();
  }

  /// Whether [channel] has anything to show in [row].
  bool hasRow(MixerChannel channel, StripElement row) {
    final kind = _mixer.stripKind(channel);
    final ch = channel.channel;
    if (kind == StripKind.main || ch == null) {
      return _rowReason(row, kind) == null;
    }
    final store = _mixer.store;
    return switch (row) {
      StripElement.processing => StripPreview.values.any(
        (part) => offersPreview(part, kind, ch),
      ),
      StripElement.pan => store.stripOffers(ch, 'pan'),
      StripElement.mute => store.stripOffers(ch, 'mute'),
      StripElement.solo => store.stripOffers(ch, 'solo'),
      _ when row.optional => _offersRow(row, ch),
      _ => true,
    };
  }

  /// Why this mixer cannot show [row] on the chosen strips.
  String? unavailable(StripElement row) {
    final reasons = [for (final kind in _kinds) _rowReason(row, kind)];
    return reasons.contains(null) ? null : reasons.first;
  }

  /// The layout of [kind] without the rows it can never have, for a picture.
  StripLayout pictured(StripKind kind) =>
      [
        for (final row in StripElement.values)
          if (row != StripElement.meter && _rowReason(row, kind) != null) row,
      ].fold(
        _mixer.stripLayout(kind),
        (layout, row) => layout.withVisibility(row, false),
      );

  String? previewUnavailable(StripPreview part) {
    final reasons = [for (final kind in _kinds) _previewReason(part, kind)];
    return reasons.contains(null) ? null : reasons.first;
  }

  Iterable<int> _channelsOf(StripKind kind) {
    // -1 stands for a main output that has no strip.
    if (kind == StripKind.main) return [_mixer.masterIdentityChannel ?? -1];
    return [
      for (final strip in _mixer.store.engine.strips)
        if (strip.key != 'main' &&
            strip.key != _mixer.store.masterProcessingTarget &&
            _mixer.store.engine.hasConnector(strip.ch) &&
            _mixer._kindOf(strip.ch) == kind)
          strip.ch,
    ];
  }

  /// Whether this mixer has strips of [kind].
  bool hasKind(StripKind kind) =>
      kind == StripKind.main ||
      !_mixer.store.engine.capsReady ||
      _channelsOf(kind).isNotEmpty;

  String? _reason(StripKind kind, bool Function(int) offers) {
    if (!_mixer.store.engine.capsReady) return null;
    final channels = _channelsOf(kind);
    if (kind != StripKind.main && channels.isEmpty) {
      return 'This mixer has no ${kind.label.toLowerCase()}';
    }
    return channels.any(offers)
        ? null
        : 'This mixer has none on ${kind == StripKind.main ? 'the main strip' : kind.label.toLowerCase()}';
  }

  bool _offersRow(StripElement row, int ch) {
    final store = _mixer.store;
    return switch (row) {
      StripElement.source => store.stripHasSource(ch),
      StripElement.automix => store.stripHasAutomix(ch),
      StripElement.groups => store.stripHasGroups(ch),
      StripElement.buttons => true,
      StripElement.sends => store.stripSends.any(
        (send) => store.stripHasSend(ch, send.key),
      ),
      _ => false,
    };
  }

  String? _rowReason(StripElement row, StripKind kind) {
    final store = _mixer.store;
    return switch (row) {
      StripElement.processing =>
        StripPreview.values.every((part) => _previewReason(part, kind) != null)
            ? _reason(kind, (_) => false)
            : null,
      _ when row.optional =>
        kind == StripKind.main
            ? 'Not on the main strip'
            : _reason(kind, (ch) => _offersRow(row, ch)),
      StripElement.pan when kind == StripKind.main => 'Not on the main strip',
      StripElement.pan => _reason(kind, (ch) => store.stripOffers(ch, 'pan')),
      StripElement.solo when kind == StripKind.main =>
        store.showMasterSolo ? null : 'This mix has no solo',
      StripElement.solo => _reason(kind, (ch) => store.stripOffers(ch, 'solo')),
      StripElement.mute when kind == StripKind.main =>
        store.showMasterMute ? null : 'This mix has no mute',
      StripElement.mute => _reason(
        kind,
        (ch) => store.stripOffers(ch, 'mute'),
      ),
      _ => null,
    };
  }

  String? _previewReason(StripPreview part, StripKind kind) =>
      _reason(kind, (ch) => offersPreview(part, kind, ch));

  /// Whether strip [ch] has anything to show in [part].
  bool offersPreview(StripPreview part, StripKind kind, int ch) {
    final store = _mixer.store;
    bool processor(ChannelTab tab) => kind == StripKind.main
        ? _mixer.hasProcessor(_mixer.master, tab)
        : store.stripHasProcessor(ch, tab);
    return switch (part) {
      StripPreview.gain => ch >= 0 && store.stripOffers(ch, 'gain'),
      StripPreview.eq => processor(ChannelTab.eq),
      StripPreview.gate => processor(ChannelTab.gate),
      StripPreview.comp => processor(ChannelTab.comp),
    };
  }

  // --- pages ----------------------------------------------------------------

  void _putPage(MixerLayer next, {MixerSetup? from}) {
    final setup = from ?? _setup;
    // A built-in page without changes needs no entry.
    final plain =
        next.builtIn &&
        next.followsBank &&
        next.width == 0 &&
        next.strips.isEmpty &&
        next.channelStrips.isEmpty &&
        next.buttons.isEmpty &&
        !next.hidden &&
        next.color == null &&
        !_renamed(next);
    _apply(plain ? setup.withoutPage(next) : setup.withPage(next));
  }

  bool _renamed(MixerLayer page) => _mixer.store.banks.any(
    (bank) => bank.key == page.id && bank.label != page.name,
  );

  /// Whether a built-in page differs from the one that comes with the mixer.
  bool get canRestore =>
      page.builtIn && _setup.builtIn(_mixer.mixerScope, page.id) != null;
  void restorePage() => _apply(_setup.withoutPage(page));

  /// Channels of the page, including ones the mixer does not show now.
  List<String> get pageKeys => _keysOf(page);

  List<String> _keysOf(MixerLayer page) => _mixer._pageKeys(page);

  void _putKeys(List<String> keys) => _putPage(
    page.copyWith(channelKeys: List.unmodifiable(keys), followsBank: false),
  );

  List<String> _withPeer(String key) {
    final strips = _mixer.store.engine.strips;
    final strip = strips.where((s) => s.key == key).firstOrNull;
    final pair = strip == null ? null : _mixer._linkedPair(strip.ch);
    if (pair == null) return [key];
    return [
      for (final ch in pair)
        for (final strip in strips)
          if (strip.ch == ch) strip.key,
    ];
  }

  void showChannel(String key, bool on) {
    final group = _withPeer(key);
    final keys = [...pageKeys]..removeWhere(group.contains);
    if (on && !_trying) _added = key;
    _putKeys(on ? [...keys, ...group] : keys);
  }

  /// The channel that was just put on the page, for the strips to show.
  String? _added;
  String? takeAdded() {
    final key = _added;
    _added = null;
    return key;
  }

  /// A new empty place, to put on the page.
  MixerChannel get newSpace => _mixer.space(freeSpace(pageKeys));

  /// An empty place before [index] of the channels on screen, or at the end.
  void addSpace(List<String> visible, [int? index]) =>
      placeChannel(visible, newSpace.key, index ?? visible.length);

  MixerLayer? _pageAt(String key) =>
      _mixer.pages.where((entry) => entry.key == key).firstOrNull?.page;

  /// Whether the page [page] has the channel [key].
  bool isOnPage(String page, String key) {
    final at = _pageAt(page);
    return at != null && !isSpace(key) && _keysOf(at).contains(key);
  }

  /// Put a channel on another page as well. The open page keeps it.
  void putOnPage(String page, String key) {
    final at = _pageAt(page);
    if (at == null || isOnPage(page, key)) return;
    final endpoint = _mixer.layerEndpoint;
    if (at.arrangementFor(endpoint) case final layout?) {
      final (width, height) = PieceKind.strip.normal;
      final piece = isSpace(key)
          ? null
          : layout.free(
              PagePiece(
                control: PieceKind.strip,
                strip: key,
                x: 0,
                y: 0,
                width: width,
                height: height,
              ),
            );
      if (piece == null) {
        if (!isSpace(key)) {
          _mixer.store.showControlNotice('No room on ${at.name}.');
        }
        return;
      }
      final next = layout.changedOn(
        layout.madeOn,
        layout,
        layout.withTiles([...layout.tiles, piece]),
      );
      return _putPage(
        at.withArrangement(endpoint!, next).copyWith(channelKeys: next.strips),
      );
    }
    final group = isSpace(key) ? [freeSpace(_keysOf(at))] : _withPeer(key);
    _putPage(
      at.copyWith(
        channelKeys: List.unmodifiable({..._keysOf(at), ...group}),
        followsBank: false,
      ),
    );
  }

  /// Show or hide every one of [channels].
  void showChannels(Iterable<String> channels, bool on) {
    final group = {for (final key in channels) ..._withPeer(key)};
    final keys = pageKeys;
    _putKeys(
      on
          ? {...keys, ...group}.toList()
          : ([...keys]..removeWhere(group.contains)),
    );
  }

  /// Put [key] at [index] among the channels on screen, or take it off the
  /// page without one.
  void placeChannel(List<String> visible, String key, int? index) {
    if (index == null) return showChannel(key, false);
    final from = visible.indexOf(key);
    if (from >= 0) return moveChannel(visible, from, index);
    final group = _withPeer(key);
    final keys = [...pageKeys]..removeWhere(group.contains);
    final next = visible.elementAtOrNull(index);
    // Linked channels stay together, so go before the first of the pair.
    final at = next == null ? -1 : keys.indexWhere(_withPeer(next).contains);
    _putKeys(keys..insertAll(at < 0 ? keys.length : at, group));
  }

  /// Move a channel among the ones on screen. Linked channels move together,
  /// and channels this mixer does not show keep their place.
  void moveChannel(List<String> visible, int from, int to) {
    if (from < 0 || from >= visible.length) return;
    final order = [...visible];
    order.insert(to.clamp(0, order.length - 1), order.removeAt(from));
    if (listEquals(order, visible)) return;
    final keys = pageKeys;
    final groups = <List<String>>[];
    final seen = <String>{};
    for (final key in keys) {
      if (seen.contains(key)) continue;
      final group = _withPeer(key).where(keys.contains).toList();
      seen.addAll(group);
      groups.add(group.isEmpty ? [key] : group);
    }
    final shown = {
      for (final key in visible)
        key: groups.where((group) => group.contains(key)).firstOrNull,
    };
    if (shown.containsValue(null)) return;
    var next = 0;
    _putKeys([
      for (final group in groups)
        ...shown.containsValue(group) ? shown[order[next++]]! : group,
    ]);
  }

  /// One page always stays in sight.
  bool get canHidePage =>
      page.hidden ||
      _mixer.pages.where((entry) => !entry.page.hidden).length > 1;
  void hidePage(bool hidden) {
    if (!hidden || canHidePage) _putPage(page.copyWith(hidden: hidden));
  }

  void colorPage(int? color) =>
      _putPage(page.copyWith(color: color, clearColor: color == null));

  void renamePage(String name) {
    if (name == page.name) return;
    _putPage(page.copyWith(name: _freeName(name)));
  }

  String _freeName(String name) {
    final names = {for (final entry in _mixer.pages) entry.page.name};
    var free = name;
    for (var n = 2; names.contains(free); n++) {
      free = '$name $n';
    }
    return free;
  }

  void _addPage(MixerLayer page) => _apply(
    _setup.withPage(page),
    page: '${MixerController._layerSelectionPrefix}${page.id}',
  );

  void addPage([MixerLayerTemplate? template]) {
    final keys =
        template?.resolve(_mixer.layerChannels).channelKeys ?? const <String>[];
    tab = lastTab = EditTab.channels;
    _addPage(
      MixerLayer(
        id: MixerLayer.newId(),
        name: _freeName(template?.name ?? 'Page ${_ownPages.length + 1}'),
        channelKeys: keys,
        scope: _mixer.mixerScope,
      ),
    );
  }

  void copyPage() => _addPage(
    MixerLayer(
      id: MixerLayer.newId(),
      name: _freeName('${page.name} copy'),
      channelKeys: List.unmodifiable(pageKeys),
      stripsPerPage: page.stripsPerPage,
      scope: _mixer.mixerScope,
      width: page.width,
      strips: page.strips,
      channelStrips: page.channelStrips,
      buttons: page.buttons,
      arrangements: page.arrangements,
      color: page.color,
    ),
  );

  List<MixerLayer> get _ownPages => _setup.pagesFor(_mixer.mixerScope).toList();

  void deletePage() {
    if (!page.builtIn) _apply(_setup.withoutPage(page), page: 'view:all');
  }

  /// Put a page at [index] in the order of the sidebar.
  void placePage(String key, int index) {
    final order = [for (final page in _mixer.pages) page.key];
    if (!order.remove(key)) return;
    order.insert(index.clamp(0, order.length), key);
    surface(_mixer.surface.copyWith(pageOrder: order));
  }

  int get _pageIndex =>
      _mixer.pages.indexWhere((page) => page.key == _mixer.selectionKey);
  bool canMovePage(int delta) =>
      _pageIndex >= 0 &&
      _pageIndex + delta >= 0 &&
      _pageIndex + delta < _mixer.pages.length;
  void movePage(int delta) {
    if (canMovePage(delta)) placePage(_mixer.selectionKey, _pageIndex + delta);
  }

  /// Show an own page on every mixer, or on this one only.
  void shareWithMixers(bool all) {
    final current = page;
    if (current.builtIn) return;
    final scope = _mixer.mixerScope;
    final pages = [..._setup.pages];
    // Another mixer can have its own page with this ID, copied from here.
    final id = pages.any((page) => page != current && page.id == current.id)
        ? MixerLayer.newId()
        : current.id;
    pages[pages.indexOf(current)] = all
        ? current.copyWith(id: id, clearScope: true)
        : current.copyWith(id: id, scope: scope);
    const prefix = MixerController._layerSelectionPrefix;
    final from = '$prefix${current.id}', to = '$prefix$id';
    SurfaceLayout moved(SurfaceLayout surface) => surface.copyWith(
      pageOrder: [for (final key in surface.pageOrder) key == from ? to : key],
      buttons: [
        for (final button in surface.buttons) button.withPageKeys({from: to}),
      ],
    );
    var next = _setup.copyWith(
      pages: id == current.id ? pages : _moved(pages, {from: to}),
    );
    if (id != current.id) {
      next = next.withSurface(scope, moved(_mixer.surface)).withSaved(scope, [
        for (final saved in savedLayouts)
          SavedSurface(saved.name, moved(saved.surface), saved.strips),
      ]);
    }
    _apply(next, page: to);
  }

  // --- a page built from pieces -----------------------------------------------

  /// Null is the one of the window.
  PageSize? _size;
  PageSize get _window => _mixer.pageFit?.size ?? PageSize.computer;

  /// The size this edit shows and changes.
  PageSize get size => _size ?? _window;

  /// A larger size is too small to touch on a phone, and is only looked at.
  bool get looking =>
      _active && size != _window && _window != PageSize.computer;

  /// Another size than the one of this window is drawn in a frame.
  bool get framed => _active && !pointing && !looking && size != _window;

  void showSize(PageSize next) {
    if (!_active || holding || pointing || next == size) return;
    _turnTo(next);
    _atPiece = null;
    if (looking) tab = null;
    _mixer._editChanged();
  }

  void _turnTo(PageSize? next) {
    if (next != null) _size = next == _window ? null : next;
  }

  PageLayout? get _page => page.arrangementFor(_mixer.layerEndpoint);

  /// Whether someone arranged the open page for this size.
  bool get ownSize => !looking && (_page?.sizes.containsKey(size) ?? false);

  /// The open page as [size] shows it.
  PageLayout? pageOn(PageSize size) {
    final page = _page;
    return page == null ? null : _mixer.pageFit?.on(size).show(page);
  }

  /// Let the page arrange itself on this size again.
  void arrangeItself() {
    final endpoint = _mixer.layerEndpoint, layout = _page;
    if (endpoint == null || layout == null || !ownSize) return;
    _putPage(page.withArrangement(endpoint, layout.withSize(size, null)));
  }

  /// Whether a page can be built from pieces on this mixer now.
  bool get canBuild => _mixer.layerEndpoint != null;

  /// Begin with a new, empty page.
  void beginNewPage() {
    begin();
    if (!_active) return;
    canBuild ? buildPage() : addPage();
  }

  /// A new page for pieces: empty, or with the strips that are on screen.
  void buildPage({bool strips = false}) {
    final endpoint = _mixer.layerEndpoint;
    if (endpoint == null) return;
    final page = strips ? this.page : null;
    final layout = PageLayout.fromStrips([
      if (strips)
        for (final channel in _mixer.placed)
          channel.spacer ? null : channel.key,
    ]);
    tab = lastTab = EditTab.channels;
    _addPage(
      MixerLayer(
        id: MixerLayer.newId(),
        name: _freeName('My page'),
        channelKeys: layout.strips,
        scope: _mixer.mixerScope,
        strips: page?.strips ?? const {},
        buttons: page?.buttons ?? const {},
        color: page?.color,
      ).withArrangement(
        endpoint,
        PageLayout(layout.tiles, madeOn: strips ? PageSize.computer : _window),
      ),
    );
  }

  /// How the open page looks on other mixers, where it differs from here.
  Map<String, PageLayout> get otherArrangements =>
      page.otherArrangements(_mixer.layerEndpoint);

  /// Whether it differed before this edit. What is above the channels to add
  /// then stays as it is while pieces are added.
  bool get differedAtStart {
    final start = _start;
    return start != null &&
        start.states[start.at].setup.pages.any(
          (saved) =>
              saved.id == page.id &&
              saved.otherArrangements(_mixer.layerEndpoint).isNotEmpty,
        );
  }

  void takeArrangement(String from) {
    final endpoint = _mixer.layerEndpoint;
    if (endpoint == null || !page.arrangements.containsKey(from)) return;
    _putPage(page.takeArrangement(endpoint, from));
  }

  void putPieces(PageLayout layout) {
    final endpoint = _mixer.layerEndpoint;
    final now = _page, shown = _mixer.pageLayout;
    if (endpoint == null || page.builtIn || looking) return;
    final next = now == null || shown == null
        ? layout
        : now.changedOn(size, shown, layout);
    _putPage(
      page.withArrangement(endpoint, next).copyWith(channelKeys: next.strips),
    );
  }

  /// Change one piece, or take it off the page without a [next]. False when
  /// there is no room for it.
  bool putPiece(PagePiece piece, PagePiece? next) {
    final layout = _mixer.pageLayout;
    final index = layout?.tiles.indexOf(piece) ?? -1;
    if (layout == null || index < 0) return true;
    if (next == null) {
      putPieces(layout.withTiles([...layout.tiles]..removeAt(index)));
      return true;
    }
    // One that grew can need another place.
    final at = layout.fits(next, replacing: index)
        ? next
        : layout.near(next, replacing: index);
    if (at != null) putPieces(layout.replace(index, at));
    return at != null;
  }

  /// Put a new piece at the first free place from the screen [from]. Null when
  /// the page is full.
  PagePiece? addPiece(PagePiece piece, {int from = 0}) {
    final layout = _mixer.pageLayout;
    final at = layout?.free(piece, from: from);
    if (layout == null || at == null) return null;
    putPieces(layout.withTiles([...layout.tiles, at]));
    return at;
  }

  /// Buttons on a piece of their own are under this and their ID.
  static const _piece = 'piece:';
  static ButtonPlace piecePlace(CustomButton button) =>
      (sidebar: false, strip: '$_piece${button.id}');

  PagePiece? _pieceAt(ButtonPlace place) =>
      !place.strip.startsWith(_piece) || place.sidebar
      ? null
      : _mixer.pageLayout?.tiles
            .where((tile) => '$_piece${tile.button?.id}' == place.strip)
            .firstOrNull;

  /// Pages of the mixer that were changed here. A text has only own pages.
  int get unsharedPages => _setup.pages
      .where((page) => page.builtIn && page.scope == _mixer.mixerScope)
      .length;

  /// Text with every own page, for another device.
  String get sharedPages => MixerLayer.encodeList([
    for (final page in _ownPages) page.shared(_mixer.layerEndpoint),
  ], from: _mixer.layoutPlace?.toJson());

  /// Pages that were made on [from], for the strips of this mixer. Null when
  /// they fit as they are.
  ({List<MixerLayer> pages, LayoutFit fit})? fitPages(
    List<MixerLayer> pages,
    LayoutPlace? from,
  ) {
    final here = _mixer.layoutPlace, endpoint = _mixer.layerEndpoint;
    if (from == null || here == null) return null;
    final fit = LayoutFit(
      MixerSetup(
        pages: [
          for (final page in pages)
            page.copyWith(
              // Its keys are only right here.
              scope: _mixer.mixerScope,
              arrangements: {
                endpoint ?? _mixer.mixerScope: ?page.arrangementFor(
                  '${from.driver}:${from.model}:',
                ),
              },
            ),
        ],
      ),
      from,
      here,
    );
    return fit.note == null ? null : (pages: fit.setup.pages, fit: fit);
  }

  /// Buttons that open a page follow it to its new key.
  static List<MixerLayer> _moved(
    List<MixerLayer> pages,
    Map<String, String> keys,
  ) => [
    for (final page in pages)
      page.buttons.isEmpty && page.arrangements.isEmpty
          ? page
          : page.withPageKeys(keys),
  ];

  /// Add shared pages. Nothing here is replaced: a page that differs from the
  /// one with its ID or name becomes another page. Pages of another mixer are
  /// not here. [onlyHere] keeps them on this mixer.
  int importPages(List<MixerLayer> incoming, {bool onlyHere = false}) {
    final pages = [..._setup.pages], here = [..._ownPages];
    const prefix = MixerController._layerSelectionPrefix;
    final moved = <String, String>{};
    for (final (index, page) in incoming.indexed) {
      if (page.builtIn || here.any((p) => p.sameAs(page))) {
        continue;
      }
      var name = page.name;
      for (var n = 2; here.any((p) => p.name == name); n++) {
        name = '${page.name} $n';
      }
      final added = page.copyWith(
        id: pages.any((p) => p.id == page.id)
            ? '${MixerLayer.newId()}_$index'
            : page.id,
        name: name,
        scope: onlyHere ? _mixer.mixerScope : null,
        clearScope: !onlyHere,
      );
      if (added.id != page.id) {
        moved['$prefix${page.id}'] = '$prefix${added.id}';
      }
      pages.add(added);
      here.add(added);
    }
    final before = _setup.pages.length, added = pages.length - before;
    if (added > 0) {
      _apply(
        _setup.copyWith(
          pages: [
            ...pages.take(before),
            ..._moved(pages.sublist(before), moved),
          ],
        ),
      );
    }
    return added;
  }

  // --- buttons ----------------------------------------------------------------

  /// [id] is the button that changes, [adds] whether the next tap is one more
  /// thing it does.
  ({ButtonPlace? place, String? id, bool adds})? _pointing;
  ({List<_EditState> states, int at})? _pointStart;

  /// The next tap on the mixer says what a button does or, without a place,
  /// which strip it goes on.
  bool get pointing => _pointing != null;
  bool get pointsAtStrip => pointing && _pointing!.place == null;

  /// Where the button goes that is not there yet.
  ButtonPlace? get newButtonPlace => switch (_pointing) {
    (:final place?, :final id, adds: _)
        when !buttonsAt(place).any((button) => button.id == id) =>
      place,
    _ => null,
  };

  /// What the button does so far.
  List<ButtonAction> get pointed => switch (_pointing) {
    (:final place?, id: final id?, adds: true) =>
      buttonsAt(place).where((other) => other.id == id).firstOrNull?.actions ??
          const [],
    _ => const [],
  };

  /// With [adds] the action comes after the ones [replaces] has. The taps go on
  /// until [endPointing] keeps the button or [stopPointing] drops it.
  void point(ButtonPlace? place, {CustomButton? replaces, bool adds = false}) {
    if (!_active || holding) return;
    // Choosing the strip first is part of the same button.
    if (!pointing) _pointStart = (states: _states, at: _at);
    _pointing = (place: place, id: replaces?.id, adds: adds);
    _mixer._editChanged();
  }

  void endPointing() {
    _pointing = null;
    _mixer._editChanged();
  }

  void stopPointing() {
    if (_pointStart case final start? when _active && pointing && !holding) {
      _states = start.states;
      _at = start.at;
    }
    _pointing = null;
    _mixer._layersChanged();
  }

  /// The button that is being placed does [action], after what was chosen for
  /// it before. Choosing the same again takes it away.
  void choose(ButtonAction action) {
    final (:place, :id, :adds) =
        _pointing ?? (place: null, id: null, adds: false);
    if (place == null) return;
    final buttons = buttonsAt(place);
    final replaced = buttons.where((other) => other.id == id).firstOrNull;
    if (adds && replaced != null) {
      final actions = replaced.actions;
      final kept = [
        for (final other in actions)
          if (!other.sameControl(action)) other,
      ];
      if (kept.length == actions.length) return addStep(place, id!, action);
      if (kept.isNotEmpty) {
        return changeButton(
          place,
          id!,
          (button) => button.copyWith(
            // A single one switches to and fro again.
            actions: kept.length == 1 ? [kept.single.withTo(null)] : kept,
          ),
        );
      }
      // A piece of the page goes with its place, so there is none for a next
      // button.
      _pointing = _pieceAt(place) != null
          ? null
          : (place: place, id: null, adds: false);
      return removeButton(place, replaced);
    }
    // A strip has room for one.
    final old = place.strip == pageButtons ? replaced : buttons.firstOrNull;
    final next = CustomButton(old?.id ?? CustomButton.newId(), [
      action,
    ], hold: old != null && old.hold && action.kind.holds);
    _pointing = (place: place, id: next.id, adds: true);
    _putButtons(place, [
      for (final button in buttons)
        if (button.id == next.id) next else button,
      if (!buttons.any((button) => button.id == next.id)) next,
    ]);
    // The same as before is no change of the layout, but the taps go on.
    _mixer._editChanged();
  }

  void addStep(ButtonPlace place, String id, ButtonAction action) =>
      changeButton(place, id, (button) {
        if (button.actions.length >= CustomButton.mostSteps) return button;
        return button.copyWith(actions: [...button.actions, action]);
      });

  void changeButton(
    ButtonPlace place,
    String id,
    CustomButton Function(CustomButton button) change,
  ) => _putButtons(place, [
    for (final other in buttonsAt(place))
      other.id == id ? change(other) : other,
  ]);

  List<CustomButton> buttonsAt(ButtonPlace place) => place.sidebar
      ? _mixer.surface.buttons
      : [?_pieceAt(place)?.button, ...?page.buttons[place.strip]];

  /// Every step switches to and fro, or always to one side.
  void switchButton(
    ButtonPlace place,
    CustomButton button,
    bool? to, {
    bool hold = false,
  }) => changeButton(place, button.id, (other) => other.always(to, hold: hold));

  void removeButton(ButtonPlace place, CustomButton button) =>
      _putButtons(place, [
        for (final other in buttonsAt(place))
          if (other.id != button.id) other,
      ]);

  /// Put a button at [index] of its place.
  void sortButton(ButtonPlace place, String id, int index) {
    final next = [...buttonsAt(place)];
    final from = next.indexWhere((button) => button.id == id);
    if (from < 0) return;
    final button = next.removeAt(from);
    _putButtons(place, next..insert(index.clamp(0, next.length), button));
  }

  /// Between the page and the sidebar, as one step.
  void moveButton(ButtonPlace from, CustomButton button) {
    if (!hold(() {})) return;
    final to = from.sidebar ? pagePlace : sidebarPlace;
    final keep = [
      for (final other in buttonsAt(from))
        if (other.id != button.id) other,
    ];
    final next = [...buttonsAt(to), button];
    attempt(() {
      _putButtons(from, keep);
      _putButtons(to, next);
    });
    release();
  }

  StripKind _kindOfKey(String key) {
    final strip = _mixer.store.engine.strips
        .where((strip) => strip.key == key)
        .firstOrNull;
    return strip == null ? StripKind.input : _mixer._kindOf(strip.ch);
  }

  void _putButtons(ButtonPlace place, List<CustomButton> next) {
    if (place.sidebar) {
      return surface(_mixer.surface.copyWith(buttons: List.unmodifiable(next)));
    }
    if (_pieceAt(place) case final piece?) {
      final button = next.firstOrNull;
      putPiece(piece, button == null ? null : piece.withButton(button));
      return;
    }
    final page = this.page;
    final buttons = {...page.buttons, place.strip: next}
      ..removeWhere((_, buttons) => buttons.isEmpty);
    final strips = {...page.strips};
    final channelStrips = {...page.channelStrips};
    if (place.strip != pageButtons) {
      // The row comes with the first button and goes with the last one.
      final kind = _kindOfKey(place.strip);
      final layout = _mixer
          .stripLayout(kind)
          .withVisibility(
            StripElement.buttons,
            buttons.keys.any(
              (key) => key != pageButtons && _kindOfKey(key) == kind,
            ),
          );
      strips[kind] = layout;
      if (layout == _setup.strip(kind)) strips.remove(kind);
      if (channelStrips[place.strip] case final own?) {
        channelStrips[place.strip] = own.withVisibility(
          StripElement.buttons,
          next.isNotEmpty,
        );
      }
    }
    _putPage(
      page.copyWith(
        buttons: buttons,
        strips: strips,
        channelStrips: channelStrips,
      ),
    );
  }

  // --- this mixer -------------------------------------------------------------

  void surface(SurfaceLayout next) =>
      _apply(_setup.withSurface(_mixer.mixerScope, next));

  List<SavedSurface> get savedLayouts => _setup.savedFor(_mixer.mixerScope);

  /// Saves what is on screen, with the changes of the open page.
  void saveLayout(String name) => _apply(
    _setup.withSaved(_mixer.mixerScope, [
      ...savedLayouts,
      SavedSurface(
        name,
        page.width == 0
            ? _mixer.surface
            : _mixer.surface.copyWith(width: page.width),
        {for (final kind in StripKind.values) kind: _mixer.stripLayout(kind)},
      ),
    ]),
  );

  /// The open page gives up its own strips and width, so the layout shows.
  void useLayout(SavedSurface layout) => _putPage(
    page.copyWith(strips: const {}, channelStrips: const {}, width: 0),
    from: _setup
        .withSurface(
          _mixer.mixerScope,
          // One without buttons leaves the ones there are. What musicians see
          // is not part of a look.
          layout.surface.copyWith(
            buttons: layout.surface.buttons.isEmpty
                ? _mixer.surface.buttons
                : null,
            unseen: _mixer.surface.unseen,
            me: _mixer.surface.me,
          ),
        )
        .copyWith(strips: {..._setup.strips, ...layout.strips}),
  );

  void deleteLayout(SavedSurface layout) => _apply(
    _setup.withSaved(_mixer.mixerScope, [...savedLayouts]..remove(layout)),
  );
}
