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
}) => showConsoleDialog<void>(
  context,
  barrierDismissible: false,
  builder: (_) => _TransferView(store, protected),
);

class _TransferView extends StatefulWidget {
  final PreparedShowStore store;
  final List<ProtectedStrip> Function() protected;
  const _TransferView(this.store, this.protected);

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
  bool _undone = false;
  final _parts = <PreparedPart>{};
  final _strips = <String>{};
  final _slots = <int>{};

  /// Protected strips, and which mixes of them get no sends.
  Set<String> _protected = const {};
  Set<String> _protectedMixes = const {};
  bool _mixesOpen = false;

  /// The names of the protected strips that the show would change.
  List<String> _protectedNames = const [];

  bool _busy = false;

  /// Settings are on their way to the mixer.
  bool _writing = false;
  String? _note;
  bool _problem = false;

  @override
  void initState() {
    super.initState();
    store.addListener(_followMixer);
    unawaited(_load());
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
      _say(null);
    });
    try {
      await work();
    } catch (error) {
      if (mounted) _say(plainError(error), problem: true);
    }
    if (!mounted) return;
    setState(() => _busy = _writing = false);
  }

  void _keep(List<PreparedModel> all) => _shows = [
    for (final show in all)
      if (show.driver == store.preparedDriver &&
          (show.edits > 0 || show.taken))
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
        message:
            '${_changes(taken.edits)} for the ${taken.label} will be deleted.',
        confirmLabel: 'Replace',
        danger: true,
      );
      if (!mounted || !replace) return;
      taken = await store.takeShow(replace: true);
    }
    _keep(await store.preparedModels());
    _say(
      taken.missing == 0
          ? 'Taken. Open it under Prepare a show.'
          : 'Taken without ${taken.missing} settings that were not sent.',
      problem: taken.missing > 0,
    );
  });

  Future<void> _compare(PreparedModel show) => _run(() async {
    final review = await store.comparePrepared(
      show,
      // Without changes there is only what was taken.
      whole: _whole || show.edits == 0,
    );
    if (!mounted) return;
    _review = review;
    final kept = widget.protected().where((strip) => strip.chosen).toList();
    _protected = {for (final strip in kept) ...strip.keys};
    _protectedMixes = {
      for (final row in review.rows) ...row.into.where(_protected.contains),
    };
    _mixesOpen = false;
    final changed = {
      ...review.strips.keys,
      ..._protectedMixes,
      for (final effect in review.effects) ...effect.strips,
    };
    _protectedNames = [
      for (final strip in kept)
        if (strip.keys.any(changed.contains)) strip.label,
    ];
    _slots
      ..clear()
      ..addAll([
        for (final effect in review.effects)
          if (!effect.strips.any(_protected.contains)) effect.slot,
      ]);
    _parts
      ..clear()
      ..addAll(review.parts.where((part) => part.usual));
    _strips
      ..clear()
      ..addAll(review.strips.keys.where((key) => !_protected.contains(key)));
  });

  PreparedChoice _choice(PreparedReview review) => review.choose(
    parts: _parts,
    strips: _strips,
    slots: _slots,
    closed: _mixesOpen ? const {} : _protectedMixes,
  );

  Future<void> _put(PreparedReview review) => _run(writing: true, () async {
    final outcome = await store.putPrepared(review, _choice(review));
    _undone = false;
    _outcome = outcome;
  });

  Future<void> _undo(PreparedOutcome outcome) => _run(writing: true, () async {
    _outcome = await store.undoPrepared(outcome.review);
    _undone = true;
  });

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
          if (outcome != null) ...[
            if (outcome.canUndo && !_undone)
              ConsoleKey(
                expand: true,
                label: 'Undo',
                icon: Icons.undo,
                onPressed: _busy ? null : () => _undo(outcome),
              ),
            ConsoleKey(
              expand: true,
              label: 'Done',
              on: true,
              tone: ConsoleKeyTone.accent,
              onPressed: _writing ? null : () => Navigator.pop(context),
            ),
          ] else if (review != null && !review.empty)
            ConsoleKey(
              expand: true,
              label: count == 0 ? 'Put on mixer' : 'Put on mixer, $count',
              on: count > 0 && held == null,
              tone: ConsoleKeyTone.accent,
              unavailableReason: held ?? 'Nothing is chosen',
              onPressed: _busy || count == 0 || held != null
                  ? null
                  : () => _put(review),
            ),
        ],
        children: [
          if (_note case final note?)
            ConsoleSections(
              children: [
                ConsolePanelNote(
                  note,
                  tone: _problem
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
              ? 'No show yet. Make one with Prepare a show'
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
                          _saved(show),
                          role: ConsoleTextRole.caption,
                          tone: ConsoleTextTone.muted,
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

  static Widget _title(String text) => Padding(
    padding: AppDesign.panelPadding,
    child: ConsoleGroupTitle(text),
  );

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

  List<Widget Function(BuildContext)> _reviewRows(
    PreparedReview review,
    PreparedChoice choice,
  ) {
    final byStrip = <String, List<PreparedDifference>>{};
    for (final row in review.rows) {
      if (!_parts.contains(row.part)) continue;
      if (!_mixesOpen && row.into.any(_protectedMixes.contains)) continue;
      (byStrip[row.strip] ??= []).add(row);
    }
    final sent = {for (final row in choice.rows) row.id};
    // One tap for all of them leaves out what is protected.
    final free = [
      for (final key in byStrip.keys)
        if (!_protected.contains(key)) key,
    ];
    final chosen = free.where(_strips.contains).length;
    void change(void Function() edit) => setState(edit);
    void flip<T>(Set<T> set, T value) =>
        change(() => set.remove(value) || set.add(value));
    String title(PreparedDifference row) =>
        '${review.strips[row.strip] ?? row.strip}, ${row.setting}';
    return [
      if (review.empty)
        (_) => _title('Nothing differs')
      else ...[
        (_) => _title('Parts'),
        for (final part in review.parts.toList()
          ..sort((a, b) => a.index - b.index))
          (_) => ConsoleCheckRow(
            label: part.label,
            checked: _parts.contains(part),
            onTap: _busy ? null : () => flip(_parts, part),
            marks: [_count(review.count(part))],
          ),
        if (_parts.contains(PreparedPart.sends) && _protectedMixes.isNotEmpty)
          (_) => ConsoleCheckRow(
            label: 'Sends into protected mixes',
            checked: _mixesOpen,
            onTap: _busy ? null : () => change(() => _mixesOpen = !_mixesOpen),
            marks: const [_shield],
          ),
        if (_protectedNames.isNotEmpty)
          (_) => _line(
            'Protected, so not chosen',
            value: _protectedNames.join(', '),
          ),
        (_) => _line('Phantom power and routing are never sent.'),
      ],
      if (choice.along.isNotEmpty) ...[
        (_) => _title('Goes along'),
        (_) => _line('What is chosen needs these too.'),
        for (final row in choice.along)
          (_) => _line(title(row), value: '${row.from} to ${row.to}'),
      ],
      if (choice.held.isNotEmpty) ...[
        (_) => _title('Not sent'),
        for (final (:row, :needs) in choice.held)
          (_) => _line(
            title(row),
            value: 'Needs ${needs.setting}, which is not chosen',
          ),
      ],
      if (_parts.contains(PreparedPart.effects) && review.effects.isNotEmpty) ...[
        (_) => _title('Effects'),
        for (final row in review.effects) ...[
          (_) => ConsoleCheckRow(
            label: 'Effect ${row.slot}',
            checked: _slots.contains(row.slot),
            onTap: _busy ? null : () => flip(_slots, row.slot),
            marks: [if (row.strips.any(_protected.contains)) _shield],
          ),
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
      if (byStrip.isNotEmpty) ...[
        (_) => _title('Channels'),
        if (free.length > 1)
          (_) => ConsoleCheckRow(
            label: 'All',
            semanticLabel: 'All channels',
            checked: chosen == free.length
                ? true
                : chosen == 0
                ? false
                : null,
            onTap: _busy
                ? null
                : () => change(
                    () => chosen == free.length
                        ? _strips.removeAll(free)
                        : _strips.addAll(free),
                  ),
          ),
        for (final MapEntry(:key, :value) in byStrip.entries) ...[
          (_) => ConsoleCheckRow(
            label: review.strips[key] ?? key,
            checked: _strips.contains(key),
            onTap: _busy ? null : () => flip(_strips, key),
            marks: [
              if (_protected.contains(key)) _shield,
              _count(value.length),
            ],
          ),
          for (final row in value)
            if (sent.contains(row.id))
              (_) => _line(row.setting, value: '${row.from} to ${row.to}'),
        ],
      ],
      if (review.lacks.isNotEmpty) ...[
        (_) => _title('Left out'),
        for (final text in review.lacks) (_) => _line(text),
      ],
    ];
  }

  List<Widget Function(BuildContext)> _resultRows(PreparedOutcome outcome) => [
    (_) => _title(
      outcome.arrived == 1
          ? _undone
                ? '1 setting is back'
                : '1 setting is on the mixer'
          : _undone
          ? '${outcome.arrived} settings are back'
          : '${outcome.arrived} settings are on the mixer',
    ),
    if (outcome.message case final message?) (_) => _line(message),
    if (outcome.overrode > 0)
      (_) => _line('Others were working on ${outcome.overrode} channels.'),
    if (outcome.missing.isNotEmpty) ...[
      (_) => _title('Did not arrive'),
      for (final text in outcome.missing) (_) => _line(text),
    ],
  ];
}
