import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../core/prepared_show.dart';
import '../core/scenes_store.dart' show ProtectedStrip;
import '../ui/console.dart';

String _changes(int count) => count == 1 ? '1 change' : '$count changes';

String _saved(PreparedModel show) => [
  if (show.edits > 0) _changes(show.edits) else if (show.taken) 'From a mixer',
  if (show.open) 'Open',
].join(', ');

/// Asks which mixer to make a show for. Null for none.
Future<({PreparedModel show, bool fresh})?> choosePreparedShow(
  BuildContext anchor,
  PreparedShowStore store,
) async {
  final List<PreparedModel> models;
  try {
    models = await store.preparedModels();
  } catch (error) {
    if (anchor.mounted) _tell(anchor, plainError(error));
    return null;
  }
  if (!anchor.mounted) return null;
  final index = await showAnchoredMenu<int>(anchor, [
    for (final (index, show) in models.indexed) ...[
      if (index > 0 && models[index - 1].driver != show.driver)
        const PopupMenuDivider(),
      PopupMenuItem(
        value: index,
        child: Row(
          spacing: AppDesign.spaceSm,
          children: [
            Expanded(
              child: Text(
                show.label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            ConsoleText(
              _saved(show),
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
            ),
          ],
        ),
      ),
    ],
  ]);
  if (index == null || !anchor.mounted) return null;
  final show = models[index];
  if (show.problem case final problem?) {
    final sure = await showConsoleConfirmation(
      anchor,
      title: show.label,
      message: problem,
      confirmLabel: 'Open',
    );
    if (!sure || !anchor.mounted) return null;
  }
  if (show.edits == 0 && !show.taken) return (show: show, fresh: false);
  final fresh = await showConsoleChoice<bool>(
    anchor,
    title: show.label,
    message: show.edits > 0
        ? '${_changes(show.edits)} saved. Starting over deletes this show.'
        : 'Taken from a mixer. Starting over deletes this show.',
    actions: const [
      ConsoleDialogAction(
        label: 'Start over',
        value: true,
        variant: ConsoleButtonVariant.destructive,
      ),
      ConsoleDialogAction(
        label: 'Continue',
        value: false,
        variant: ConsoleButtonVariant.primary,
      ),
    ],
  );
  return fresh == null ? null : (show: show, fresh: fresh);
}

void _tell(BuildContext context, String message) => showConsoleNotice(
  context,
  ConsoleNotice(message, icon: Icons.block, problem: true),
);

/// Takes a show from the connected mixer, or puts one on it. What the open
/// scene show protects is not chosen from the start.
Future<void> showPreparedTransfer(
  BuildContext context,
  PreparedShowStore store, {
  required List<ProtectedStrip> Function() protected,

  /// This device can open a show without a mixer.
  required bool preparesHere,

  /// Take back what was sent last, instead of anything new.
  bool undo = false,
}) => showConsoleDialog<void>(
  context,
  barrierDismissible: false,
  builder: (_) => _TransferView(store, protected, preparesHere, undo),
);

class _TransferView extends StatefulWidget {
  final PreparedShowStore store;
  final List<ProtectedStrip> Function() protected;
  final bool preparesHere, undo;
  const _TransferView(this.store, this.protected, this.preparesHere, this.undo);

  @override
  State<_TransferView> createState() => _TransferViewState();
}

class _TransferViewState extends State<_TransferView> {
  PreparedShowStore get store => widget.store;
  late Object _session = store.preparedSession;

  List<PreparedModel>? _shows;
  bool _whole = false;
  PreparedReview? _review;
  PreparedOutcome? _outcome;
  final _parts = <PreparedPart>{};
  final _places = <String>{};
  final _slots = <int>{};

  /// What the open scene show protects and this show would change. Nothing of
  /// it is sent before somebody opens it here.
  List<ProtectedStrip> _protected = const [];
  final _opened = <String>{};

  bool _busy = false;

  /// Settings are on their way to the mixer.
  bool _writing = false;

  /// The work was asked to stop, and has not ended yet.
  bool _stopping = false;
  String? _note;
  bool _problem = false;

  @override
  void initState() {
    super.initState();
    store.addListener(_followMixer);
    unawaited(_begin());
  }

  @override
  void dispose() {
    store.removeListener(_followMixer);
    super.dispose();
  }

  /// What was compared belongs to one connection.
  void _followMixer() {
    final session = store.preparedSession;
    if (session == _session) return;
    setState(() {
      _session = session;
      if (_writing) return;
      if (_review != null || _outcome != null) {
        _say('The mixer changed. Compare again.', problem: true);
      }
      _review = null;
      _outcome = null;
    });
  }

  Future<void> _begin() async {
    if (widget.undo) {
      if (store.preparedUndo case final review?) return _undo(review);
    }
    await _load();
  }

  void _say(String? note, {bool problem = false}) {
    _note = note;
    _problem = problem;
  }

  Future<void> _run(
    Future<void> Function() work, {
    bool writing = false,
  }) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _writing = writing;
      _stopping = false;
      _say(null);
    });
    try {
      await work();
    } catch (error) {
      if (mounted) _say(plainError(error), problem: true);
    }
    if (!mounted) return;
    setState(() => _busy = _writing = _stopping = false);
  }

  void _stop() {
    if (!_busy || _stopping) return;
    setState(() => _stopping = true);
    store.stopPrepared();
  }

  void _keep(List<PreparedModel> all) => _shows = [
    for (final show in all)
      if (show.driver == store.preparedDriver &&
          (show.edits > 0 || show.taken || show.problem != null))
        show,
  ];

  Future<void> _load() => _run(() async => _keep(await store.preparedModels()));

  Future<void> _take() => _run(() async {
    var taken = await store.takeShow();
    if (!mounted) return;
    if (!taken.taken) {
      final replace = await showConsoleConfirmation(
        context,
        title: 'Replace show?',
        message: taken.edits > 0
            ? '${_changes(taken.edits)} for the ${taken.label} will be deleted.'
            : 'The show taken from the ${taken.label} before will be deleted.',
        confirmLabel: 'Replace',
        danger: true,
      );
      if (!mounted || !replace) return;
      taken = await store.takeShow(replace: true);
    }
    _keep(await store.preparedModels());
    _say(
      taken.missing == 0
          ? widget.preparesHere
                ? 'Taken. Open it under Prepare a show.'
                : 'Taken.'
          : 'Taken without ${taken.missing} settings that were not sent.',
      problem: taken.missing > 0,
    );
  });

  Future<void> _compare(PreparedModel show) => _run(() async {
    final strips = widget.protected().where((strip) => strip.chosen).toList();
    final review = await store.comparePrepared(
      show,
      // Without changes there is only what was taken.
      whole: _whole || show.edits == 0,
      protected: [for (final strip in strips) ...strip.keys],
    );
    if (!mounted) return;
    _review = review;
    final reached = {
      for (final row in review.rows) ...row.reaches,
      for (final effect in review.effects) ...effect.reaches,
    };
    _protected = [
      for (final strip in strips)
        if (strip.keys.any(reached.contains)) strip,
    ];
    _opened.clear();
    _slots
      ..clear()
      ..addAll(review.effects.map((effect) => effect.slot));
    _parts
      ..clear()
      ..addAll(review.parts.where((part) => part.usual));
    _places
      ..clear()
      ..addAll(review.places.map((place) => place.id));
  });

  /// The keys of what is protected and was not opened.
  Set<String> get _closed => {
    for (final strip in _protected)
      if (!strip.keys.every(_opened.contains)) ...strip.keys,
  };

  PreparedChoice _choice(PreparedReview review) => review.choose(
    parts: _parts,
    places: _places,
    slots: _slots,
    closed: _closed,
  );

  Future<void> _put(PreparedReview review) => _run(writing: true, () async {
    try {
      _outcome = await store.putPrepared(review, _choice(review));
    } catch (_) {
      await _refresh();
      rethrow;
    }
  });

  Future<void> _undo(int review) => _run(writing: true, () async {
    try {
      _outcome = await store.undoPrepared(review);
    } catch (_) {
      await _refresh();
      rethrow;
    }
  });

  /// The list also says whether the last show can still be taken back.
  Future<void> _refresh() async {
    try {
      _keep(await store.preparedModels());
    } catch (_) {
      _shows ??= const [];
    }
  }

  Future<void> _discard(PreparedModel show) async {
    final sure = await showConsoleConfirmation(
      context,
      title: 'Delete show?',
      message: show.label,
      confirmLabel: 'Delete',
      danger: true,
    );
    if (!mounted || !sure) return;
    await _run(() async => _keep(await store.discardPrepared(show)));
  }

  void _back() => setState(() {
    _review = null;
    _outcome = null;
    _say(null);
  });

  @override
  Widget build(BuildContext context) {
    final review = _review, outcome = _outcome;
    final held = store.canPrepareMixer
        ? store.preparedHeld
        : 'Connect the mixer first';
    final choice = review == null ? null : _choice(review);
    final count = choice?.count ?? 0;
    return PopScope(
      canPop: !_writing,
      child: ConsoleToolPanel(
        title: outcome != null
            ? 'Result'
            : review != null
            ? review.label
            : 'Prepared shows',
        height: AppDesign.touchTarget * 14,
        busy: _busy,
        leading: review != null && outcome == null
            ? ConsoleIconButton(
                label: 'Back to shows',
                onPressed: _busy ? null : _back,
                child: const Icon(Icons.arrow_back),
              )
            : null,
        end: _writing ? const SizedBox.shrink() : null,
        keys: [
          if (_busy && (_writing || _shows != null))
            ConsoleKey(
              expand: true,
              label: _stopping ? 'Stopping…' : 'Stop',
              icon: Icons.stop,
              unavailableReason: 'It stops after what is on its way',
              onPressed: _stopping ? null : _stop,
            )
          else if (outcome != null) ...[
            if (outcome.canUndo)
              ConsoleKey(
                expand: true,
                label: outcome.undone ? 'Undo the rest' : 'Undo',
                icon: Icons.undo,
                onPressed: () => _undo(outcome.review),
              ),
            ConsoleKey(
              expand: true,
              label: 'Done',
              on: true,
              tone: ConsoleKeyTone.accent,
              onPressed: () => Navigator.pop(context),
            ),
          ] else if (review != null && !review.empty)
            ConsoleKey(
              expand: true,
              label: count == 0 ? 'Put on mixer' : 'Put on mixer, $count',
              on: count > 0 && held == null,
              tone: ConsoleKeyTone.accent,
              unavailableReason: held ?? 'Nothing is chosen',
              onPressed: count == 0 || held != null ? null : () => _put(review),
            ),
        ],
        children: [
          // Always there, so that nothing below it moves.
          ConsoleSections(
            children: [
              ConsolePanelNote(
                _note ?? _hint(review, outcome),
                tone: _note == null
                    ? ConsoleTextTone.muted
                    : _problem
                    ? ConsoleTextTone.warning
                    : ConsoleTextTone.normal,
              ),
            ],
          ),
          if (outcome != null)
            _list(_resultRows(outcome))
          else if (review != null)
            _list(_reviewRows(review, choice!))
          else
            Expanded(
              child: ConsoleMoreBelow(
                child: SingleChildScrollView(child: _home(held)),
              ),
            ),
        ],
      ),
    );
  }

  String _hint(PreparedReview? review, PreparedOutcome? outcome) {
    if (_stopping) return 'Stopping';
    if (_writing) return 'What gets louder is sent last';
    if (outcome != null) {
      return outcome.message ??
          (outcome.missing.isEmpty ? 'All of it arrived' : 'Not all arrived');
    }
    return review == null
        ? 'Shows made without a mixer'
        : 'Phantom power and routing are never sent';
  }

  Widget _list(List<Widget Function(BuildContext)> rows) => ConsolePanelList(
    itemCount: rows.length,
    itemBuilder: (context, index) => rows[index](context),
  );

  Widget _home(String? held) {
    final shows = _shows;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        ConsoleGroup(
          title: 'Take from the mixer',
          note: 'Copies its settings, to change them without the mixer',
          children: [
            ConsoleKey(
              expand: true,
              label: 'Take show',
              icon: Icons.download_outlined,
              unavailableReason: 'Connect the mixer first',
              onPressed: _busy || !store.canPrepareMixer ? null : _take,
            ),
          ],
        ),
        ConsoleGroup(
          title: 'Put on the mixer',
          note: shows == null
              ? 'Reading the shows'
              : shows.isEmpty
              ? widget.preparesHere
                    ? 'No show yet. Make one with Prepare a show'
                    : 'No show yet'
              : 'Shows the differences first',
          children: [
            if (shows?.any((show) => show.taken && show.edits > 0) == true)
              ConsoleSwitchRow(
                label: 'Also what was not changed',
                value: _whole,
                onChanged: _busy
                    ? null
                    : (value) => setState(() => _whole = value),
              ),
            for (final show in shows ?? const <PreparedModel>[])
              Row(
                spacing: AppDesign.spaceSm,
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        ConsoleText(
                          show.label,
                          role: ConsoleTextRole.controlLabel,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        ConsoleText(
                          show.problem ?? _saved(show),
                          role: ConsoleTextRole.caption,
                          tone: show.problem == null
                              ? ConsoleTextTone.muted
                              : ConsoleTextTone.warning,
                        ),
                      ],
                    ),
                  ),
                  ConsoleIconButton(
                    label: 'Delete ${show.label}',
                    onPressed: _busy ? null : () => _discard(show),
                    child: const Icon(Icons.delete_outline),
                  ),
                  ConsoleKey(
                    label: 'Compare',
                    semanticLabel: 'Compare ${show.label}',
                    unavailableReason: held,
                    onPressed: _busy || held != null
                        ? null
                        : () => _compare(show),
                  ),
                ],
              ),
          ],
        ),
      ],
    );
  }

  static Widget _title(String text) =>
      Padding(padding: AppDesign.panelPadding, child: ConsoleGroupTitle(text));

  static Widget _line(String text, {String? value}) => Padding(
    padding: const EdgeInsets.symmetric(
      horizontal: AppDesign.spaceMd,
      vertical: AppDesign.spaceSm,
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ConsoleText(text),
        if (value != null)
          ConsoleText(
            value,
            role: ConsoleTextRole.smallLabel,
            tone: ConsoleTextTone.muted,
          ),
      ],
    ),
  );

  static Widget _count(int count) => ConsoleText(
    '$count',
    role: ConsoleTextRole.controlLabel,
    tone: ConsoleTextTone.muted,
  );

  static const _shield = Icon(
    Icons.shield_outlined,
    size: AppDesign.iconSize,
    semanticLabel: 'Protected',
  );

  /// Nothing here comes or goes with a tick but the lists at the end.
  List<Widget Function(BuildContext)> _reviewRows(
    PreparedReview review,
    PreparedChoice choice,
  ) {
    final closed = choice.closed;
    void flip<T>(Set<T> set, T value) =>
        setState(() => set.remove(value) || set.add(value));
    final byPlace = {
      for (final place in review.places)
        place.id: [
          for (final row in review.rows)
            if (row.place == place.id) row,
        ],
    };
    // What is all protected stays out of one tap for all channels.
    bool shut(PreparedPlace place) =>
        byPlace[place.id]!.every((row) => row.reaches.any(closed.contains));
    final free = [
      for (final place in review.places)
        if (!shut(place)) place.id,
    ];
    final chosen = free.where(_places.contains).length;
    String name(PreparedDifference row) => '${row.title}, ${row.setting}';
    return [
      if (review.empty)
        (_) => _title('Nothing differs')
      else ...[
        (_) => _title('Parts'),
        for (final part in review.parts)
          (_) => ConsoleCheckRow(
            label: part.label,
            checked: _parts.contains(part),
            onTap: _busy ? null : () => flip(_parts, part),
            marks: [_count(review.count(part))],
          ),
      ],
      if (_protected.isNotEmpty) ...[
        (_) => _title('Protected'),
        for (final strip in _protected)
          (_) => ConsoleCheckRow(
            label: 'Change ${strip.label}',
            checked: strip.keys.every(_opened.contains),
            onTap: _busy
                ? null
                : () => setState(
                    () => strip.keys.every(_opened.contains)
                        ? _opened.removeAll(strip.keys)
                        : _opened.addAll(strip.keys),
                  ),
            marks: const [_shield],
          ),
      ],
      if (review.effects.isNotEmpty) ...[
        (_) => _title('Effects'),
        for (final row in review.effects) ...[
          (_) {
            final kept = row.reaches.any(closed.contains);
            final on =
                !kept &&
                _parts.contains(PreparedPart.effects) &&
                _slots.contains(row.slot);
            return ConsoleCheckRow(
              label: 'Effect ${row.slot}',
              semanticLabel: kept
                  ? 'Effect ${row.slot}, used by a protected channel'
                  : null,
              checked: on,
              onTap: _busy || kept
                  ? null
                  : () => setState(() {
                      if (on) {
                        _slots.remove(row.slot);
                      } else if (_parts.add(PreparedPart.effects)) {
                        // Only the one that was tapped.
                        _slots
                          ..clear()
                          ..add(row.slot);
                      } else {
                        _slots.add(row.slot);
                      }
                    }),
              marks: [if (row.reaches.isNotEmpty) _shield],
            );
          },
          (_) => _line(
            row.from == row.to
                ? '${row.to}, ${row.values} values'
                : '${row.from} to ${row.to}',
            value: switch (row.on) {
              true => 'It is off on the mixer and will be heard',
              false => 'It will no longer be heard',
              null => null,
            },
          ),
        ],
      ],
      if (review.places.isNotEmpty) ...[
        (_) => _title('Channels'),
        if (review.places.length > 1)
          (_) => ConsoleCheckRow(
            label: 'All',
            semanticLabel: 'All channels',
            checked: free.isNotEmpty && chosen == free.length
                ? true
                : chosen == 0
                ? false
                : null,
            onTap: _busy || free.isEmpty
                ? null
                : () => setState(
                    () => chosen == free.length
                        ? _places.removeAll(free)
                        : _places.addAll(free),
                  ),
          ),
        for (final place in review.places)
          (_) => Row(
            children: [
              Expanded(
                child: ConsoleCheckRow(
                  label: place.label,
                  semanticLabel: shut(place)
                      ? '${place.label}, protected'
                      : null,
                  checked: !shut(place) && _places.contains(place.id),
                  onTap: _busy || shut(place)
                      ? null
                      : () => flip(_places, place.id),
                  marks: [
                    if (byPlace[place.id]!.any((row) => row.reaches.isNotEmpty))
                      _shield,
                    _count(byPlace[place.id]!.length),
                  ],
                ),
              ),
              Builder(
                builder: (anchor) => ConsoleIconButton(
                  label: 'Changes of ${place.label}',
                  onPressed: () => _showChanges(anchor, place, byPlace),
                  child: const Icon(Icons.list),
                ),
              ),
            ],
          ),
      ],
      if (choice.along.isNotEmpty) ...[
        (_) => _title('Goes along'),
        (_) => _line('What is chosen needs these too.'),
        for (final row in choice.along)
          (_) => _line(name(row), value: '${row.from} to ${row.to}'),
      ],
      if (choice.held.isNotEmpty || choice.kept.isNotEmpty) ...[
        (_) => _title('Not sent'),
        for (final (:row, :needs) in choice.held)
          (_) => _line(
            name(row),
            value: 'Needs ${needs.setting}, which is not chosen',
          ),
        for (final row in choice.kept)
          (_) => _line(name(row), value: 'Changes ${_keptBy(row, closed)}'),
      ],
      if (review.lacks.isNotEmpty) ...[
        (_) => _title('Left out'),
        for (final text in review.lacks) (_) => _line(text),
      ],
    ];
  }

  /// The names of what a change reaches and nobody opened.
  String _keptBy(PreparedDifference row, Set<String> closed) => [
    for (final strip in _protected)
      if (strip.keys.any(
        (key) => closed.contains(key) && row.reaches.contains(key),
      ))
        strip.label,
  ].join(', ');

  void _showChanges(
    BuildContext anchor,
    PreparedPlace place,
    Map<String, List<PreparedDifference>> byPlace,
  ) => unawaited(
    showAnchoredPopover<void>(anchor, (context) {
      final rows = byPlace[place.id]!;
      return ConsoleToolPanelBody(
        title: place.label,
        children: [
          Flexible(
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final row in rows)
                    _line(
                      place.keys.length > 1
                          ? '${row.title}, ${row.setting}'
                          : row.setting,
                      value: '${row.from} to ${row.to}',
                    ),
                ],
              ),
            ),
          ),
        ],
      );
    }),
  );

  List<Widget Function(BuildContext)> _resultRows(PreparedOutcome outcome) => [
    (_) => _title(
      outcome.arrived == 1
          ? outcome.undone
                ? '1 setting is back'
                : '1 setting is on the mixer'
          : outcome.undone
          ? '${outcome.arrived} settings are back'
          : '${outcome.arrived} settings are on the mixer',
    ),
    if (outcome.overrode > 0)
      (_) => _line('Others were working on ${outcome.overrode} channels.'),
    if (outcome.missing.isNotEmpty) ...[
      (_) => _title('Did not arrive'),
      for (final text in outcome.missing) (_) => _line(text),
    ],
  ];
}
