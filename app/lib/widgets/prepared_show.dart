import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../core/prepared_show.dart';
import '../core/prepared_transfer.dart';
import '../ui/console.dart';
import 'bar_progress.dart';

String _saved(PreparedModel show) => [
  if (show.edits > 0)
    preparedChanges(show.edits)
  else if (show.taken)
    'Copied from a mixer',
  if (show.open) 'open now',
].join(', ');

bool _isSaved(PreparedModel show) =>
    show.edits > 0 || show.taken || show.open || show.problem != null;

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
  PopupMenuItem<int> item(int index) => PopupMenuItem(
    value: index,
    child: Row(
      spacing: AppDesign.spaceSm,
      children: [
        Expanded(
          child: Text(
            models[index].label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        ConsoleText(
          _saved(models[index]),
          role: ConsoleTextRole.caption,
          tone: ConsoleTextTone.muted,
        ),
      ],
    ),
  );
  PopupMenuItem<int> title(String text) => PopupMenuItem(
    enabled: false,
    child: ConsoleText(
      text,
      role: ConsoleTextRole.smallLabel,
      tone: ConsoleTextTone.muted,
    ),
  );
  final saved = [
    for (final (index, show) in models.indexed)
      if (_isSaved(show)) index,
  ];
  final others = [
    for (final index in models.indexed.map((row) => row.$1))
      if (!saved.contains(index)) index,
  ];
  final index = await showAnchoredMenu<int>(anchor, [
    if (saved.isNotEmpty) ...[
      title('Saved'),
      for (final index in saved) item(index),
      if (others.isNotEmpty) ...[const PopupMenuDivider(), title('New')],
    ],
    for (final (place, index) in others.indexed) ...[
      if (place > 0 && models[others[place - 1]].driver != models[index].driver)
        const PopupMenuDivider(),
      item(index),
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
    message:
        '${show.edits > 0 ? '${preparedChanges(show.edits)} saved' : 'Copied from a mixer'}. '
        'There is one prepared show for each model. '
        'Starting over deletes this one.',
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

/// Opens the panel of [transfer], as it is now or at what an undo brings back.
/// It goes on where the panel closes while something is sent.
Future<void> showPreparedTransfer(
  BuildContext context,
  PreparedTransfer transfer, {
  bool undo = false,
}) async {
  unawaited(transfer.open(undo: undo));
  await showConsoleDialog<void>(
    context,
    barrierDismissible: false,
    builder: (_) => _TransferPanel(transfer),
  );
  transfer.close();
}

/// Over the readout of the toolbar while a prepared show is sent and its panel
/// is closed, and then how it ended. [child] is there the rest of the time.
class PreparedBar extends StatelessWidget {
  final PreparedTransfer transfer;
  final VoidCallback onOpen;
  final Widget child;
  const PreparedBar({
    super.key,
    required this.transfer,
    required this.onOpen,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: transfer,
    builder: (context, _) {
      if (!transfer.inBar) return child;
      final sends = transfer.writing;
      return BarProgress(
        text: transfer.summary,
        pending: sends,
        warning: transfer.summaryWarns,
        value: sends ? transfer.share : null,
        onTap: onOpen,
        action: (narrow) => sends
            ? ConsoleButton(
                variant: ConsoleButtonVariant.quiet,
                onPressed: transfer.stopping ? null : transfer.stop,
                icon: narrow ? null : Icons.stop,
                label: 'Stop',
              )
            : Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  ConsoleIconButton(
                    label: 'Show result',
                    onPressed: onOpen,
                    child: const Icon(Icons.list),
                  ),
                  ConsoleIconButton(
                    label: 'Dismiss result',
                    onPressed: transfer.dismiss,
                    child: const Icon(Icons.close),
                  ),
                ],
              ),
      );
    },
  );
}

class _TransferPanel extends StatefulWidget {
  final PreparedTransfer transfer;
  const _TransferPanel(this.transfer);

  @override
  State<_TransferPanel> createState() => _TransferPanelState();
}

typedef _Rows = List<Widget Function(BuildContext)>;

class _TransferPanelState extends State<_TransferPanel> {
  PreparedTransfer get transfer => widget.transfer;
  PreparedShowStore get store => transfer.store;

  /// A tap that was meant for the key before does nothing.
  static const _settle = Duration(milliseconds: 600);
  final _since = Stopwatch()..start();
  Object? _keys;

  void _keysAre(Object keys) {
    if (_keys == keys) return;
    _keys = keys;
    _since.reset();
  }

  VoidCallback? _settled(VoidCallback? act) => act == null
      ? null
      : () {
          if (_since.elapsed >= _settle) act();
        };

  Future<void> _copy() async {
    final found = await transfer.copy();
    if (found == null || found.taken || !mounted) return;
    final replace = await showConsoleConfirmation(
      context,
      title: 'Replace prepared show?',
      message: found.edits > 0
          ? '${preparedChanges(found.edits)} for the ${found.label} will be '
                'deleted.'
          : 'What was copied from the ${found.label} before will be deleted.',
      confirmLabel: 'Replace',
      danger: true,
    );
    if (mounted && replace) await transfer.copy(replace: true);
  }

  Future<void> _more(BuildContext anchor, PreparedModel show) async {
    final chosen = await showAnchoredMenu<String>(anchor, [
      PopupMenuItem(
        value: 'delete',
        child: Text(
          'Delete',
          style: TextStyle(
            color: consoleTextColor(anchor, ConsoleTextTone.danger),
          ),
        ),
      ),
    ]);
    if (chosen != 'delete' || !mounted) return;
    final about = _saved(show);
    final sure = await showConsoleConfirmation(
      context,
      title: 'Delete prepared show?',
      message:
          '${show.label}${about.isEmpty ? '' : ', $about'}. '
          'This cannot be undone.',
      confirmLabel: 'Delete',
      danger: true,
    );
    if (mounted && sure) await transfer.discard(show);
  }

  Future<void> _put(PreparedReview review) async {
    final choice = transfer.choice(review);
    final locks = store.preparedLocks(review, choice);
    final sure = await showConsoleConfirmation(
      context,
      title:
          'Change ${preparedSettings(choice.count)} on '
          '${transfer.mixerName()}?',
      message: [
        'They are heard at once.',
        if (locks == 1)
          'Somebody else is working on 1 of these channels. It changes too.'
        else if (locks > 1)
          'Others are working on $locks of these channels. They change too.',
      ].join(' '),
      confirmLabel: 'Put on mixer',
    );
    if (mounted && sure) await transfer.put();
  }

  @override
  Widget build(BuildContext context) =>
      ListenableBuilder(listenable: transfer, builder: _panel);

  Widget _panel(BuildContext context, Widget? _) {
    final page = transfer.page, review = transfer.review;
    final busy = transfer.busy;
    _keysAre((page, busy, transfer.writing));
    final choice = page == PreparedPage.review && review != null
        ? transfer.choice(review)
        : null;
    return ConsoleToolPanel(
      title: 'Prepared show for ${transfer.mixerName()}',
      height: AppDesign.touchTarget * 14,
      busy: busy,
      leading: page == PreparedPage.shows
          ? null
          : ConsoleIconButton(
              label: 'Back to prepared shows',
              onPressed: busy ? null : _settled(transfer.back),
              child: const Icon(Icons.arrow_back),
            ),
      endAir: 0,
      // The two take turns in one place, which nothing else ever has.
      end: busy
          ? ConsoleKey(
              width: AppDesign.touchTarget * 2,
              horizontalPadding: AppDesign.spaceXs,
              label: transfer.stopping ? 'Stopping' : 'Stop',
              icon: transfer.stopping ? null : Icons.stop,
              unavailableReason: 'It stops after what is on its way',
              onPressed: transfer.stopping ? null : transfer.stop,
            )
          : ConsoleKey(
              width: AppDesign.touchTarget * 2,
              horizontalPadding: AppDesign.spaceXs,
              label: 'Close',
              onPressed: _settled(() => Navigator.pop(context)),
            ),
      keys: [?_key(context, review, choice)],
      children: [
        // Always there, so that nothing below it moves.
        ConsoleSections(
          children: [
            ConsolePanelNote(
              transfer.note ?? _line1(review),
              tone: transfer.note != null && transfer.problem
                  ? ConsoleTextTone.warning
                  : ConsoleTextTone.normal,
            ),
          ],
        ),
        if (page == PreparedPage.shows)
          Expanded(
            child: ConsoleMoreBelow(
              child: SingleChildScrollView(child: _home()),
            ),
          )
        else
          _list(switch (page) {
            PreparedPage.review when choice != null => _reviewRows(
              review!,
              choice,
            ),
            PreparedPage.back when review != null => _backRows(review),
            PreparedPage.result => _resultRows(),
            _ => const [],
          }),
      ],
    );
  }

  /// The one key at the bottom. Each page has it in the same place.
  Widget? _key(
    BuildContext context,
    PreparedReview? review,
    PreparedChoice? choice,
  ) {
    Widget key(
      String label,
      IconData? icon,
      VoidCallback? act, {
      String? reason,
      bool main = false,
    }) => ConsoleKey(
      expand: true,
      label: label,
      icon: icon,
      on: main && act != null,
      tone: ConsoleKeyTone.accent,
      unavailableReason: reason,
      onPressed: _settled(act),
    );
    final held = store.canPrepareMixer
        ? store.preparedHeld
        : 'Connect the mixer first';
    final outcome = transfer.outcome;
    return switch (transfer.page) {
      PreparedPage.shows => null,
      PreparedPage.result when transfer.writing => key(
        'Show mixer',
        Icons.tune,
        () => Navigator.pop(context),
      ),
      PreparedPage.result => key(
        outcome == null || outcome.undone
            ? 'Undo the rest'
            : 'Undo ${preparedSettings(outcome.arrived)}',
        Icons.undo,
        transfer.canUndo && held == null ? transfer.undo : null,
        reason: transfer.canUndo ? held : transfer.undoLimit,
      ),
      PreparedPage.back => key(
        review == null ? 'Undo' : 'Undo ${preparedSettings(review.count)}',
        Icons.undo,
        review == null || held != null ? null : transfer.undo,
        reason: held ?? 'Wait until this is read',
        main: true,
      ),
      PreparedPage.review => key(
        choice == null || choice.count == 0
            ? 'Put on mixer'
            : 'Put on mixer, ${choice.count}',
        null,
        review == null || choice!.count == 0 || held != null
            ? null
            : () => _put(review),
        reason:
            held ??
            (review?.empty == true ? 'Nothing differs' : 'Nothing is chosen'),
        main: true,
      ),
    };
  }

  /// What the page is about, in one line.
  String _line1(PreparedReview? review) {
    switch (transfer.page) {
      case PreparedPage.shows:
        return !store.canPrepareMixer
            ? 'Connect the mixer first'
            : store.preparedHeld ?? 'Phantom power and routing are never sent';
      case PreparedPage.result:
        return transfer.writing ? transfer.progress : transfer.result;
      case PreparedPage.back:
        return review == null
            ? 'Reading what was changed'
            : '${preparedSettings(review.count)} go back to what they were';
      case PreparedPage.review:
        if (review == null || review.empty) return 'Nothing differs';
        final differ = review.count == 1
            ? '1 setting differs.'
            : '${review.count} settings differ.';
        return switch (review.guarded) {
          0 => differ,
          1 => '$differ 1 is protected.',
          final count => '$differ $count are protected.',
        };
    }
  }

  Widget _list(_Rows rows) => ConsolePanelList(
    itemCount: rows.length,
    itemBuilder: (context, index) => rows[index](context),
  );

  Widget _home() {
    final shows = transfer.shows, busy = transfer.busy;
    final held = !store.canPrepareMixer || store.preparedHeld != null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        ConsoleGroup(
          title: 'Put on this mixer',
          note: shows == null
              ? busy
                    ? 'Reading the prepared shows'
                    : 'The prepared shows could not be read'
              : shows.isEmpty
              ? transfer.others > 0
                    ? '${transfer.others} for another mixer'
                    : 'Nothing is prepared for this mixer yet'
              : 'Shows what differs before anything is sent',
          children: [
            if (shows == null)
              ConsoleKey(
                expand: true,
                label: 'Try again',
                icon: Icons.refresh,
                unavailableReason: 'Reading the prepared shows',
                onPressed: busy ? null : transfer.load,
              ),
            for (final show in shows ?? const <PreparedModel>[])
              Row(
                children: [
                  Expanded(
                    child: ConsoleNavigationTile(
                      label: show.label,
                      detail: show.problem ?? _saved(show),
                      onTap: busy || held ? null : () => transfer.compare(show),
                    ),
                  ),
                  Builder(
                    builder: (anchor) => ConsoleIconButton(
                      label: 'More for ${show.label}',
                      onPressed: busy ? null : () => _more(anchor, show),
                      child: const Icon(Icons.more_horiz),
                    ),
                  ),
                ],
              ),
            if (shows?.any((show) => show.taken && show.edits > 0) == true)
              ConsoleChoicesRow<bool>(
                label: 'Send',
                options: const [(false, 'My changes'), (true, 'Everything')],
                selected: transfer.whole,
                onSelected: busy ? null : (whole) => transfer.whole = whole,
              ),
          ],
        ),
        ConsoleGroup(
          title: 'Copy from this mixer',
          note: 'Saves its settings, to change them without the mixer',
          children: [
            ConsoleKey(
              expand: true,
              label: 'Save a copy',
              icon: Icons.download_outlined,
              unavailableReason: 'Connect the mixer first',
              onPressed: busy || !store.canPrepareMixer ? null : _copy,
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

  static String _name(PreparedDifference row) => '${row.title}, ${row.setting}';

  static String _effect(PreparedEffect row) => row.from == row.to
      ? '${row.to}, ${row.values} values'
      : '${row.from} to ${row.to}';

  static String? _heard(PreparedEffect row) => switch (row.on) {
    true => 'It is off on the mixer and will be heard',
    false => 'It will no longer be heard',
    null => null,
  };

  static Map<String, List<PreparedDifference>> _byPlace(PreparedReview review) {
    final found = <String, List<PreparedDifference>>{
      for (final place in review.places) place.id: [],
    };
    for (final row in review.rows) {
      found[row.place]?.add(row);
    }
    return found;
  }

  /// [row], and a key that opens what is behind it.
  Widget _with(
    Widget row, {
    required String label,
    required void Function(BuildContext anchor) onOpen,
  }) => Row(
    children: [
      Expanded(child: row),
      Builder(
        builder: (anchor) => ConsoleIconButton(
          label: label,
          onPressed: () => onOpen(anchor),
          child: const Icon(Icons.list),
        ),
      ),
    ],
  );

  /// Rows beside what opened them. They follow the choice as it changes.
  void _showRows(
    BuildContext anchor,
    String title,
    _Rows Function(PreparedReview review) rows,
  ) => unawaited(
    showAnchoredPopover<void>(
      anchor,
      (context) => ListenableBuilder(
        listenable: transfer,
        builder: (context, _) {
          final list = switch (transfer.review) {
            final review? => rows(review),
            null => <Widget Function(BuildContext)>[],
          };
          return ConsoleToolPanelBody(
            title: title,
            children: [
              Flexible(
                child: ListView.builder(
                  shrinkWrap: true,
                  padding: EdgeInsets.zero,
                  itemCount: list.length,
                  itemBuilder: (context, index) => list[index](context),
                ),
              ),
            ],
          );
        },
      ),
    ),
  );

  void _showChanges(BuildContext anchor, PreparedPlace place) => _showRows(
    anchor,
    place.label,
    (review) => [
      for (final row in review.rows)
        if (row.place == place.id)
          (_) => _line(
            place.keys.length > 1 ? _name(row) : row.setting,
            value: '${row.from} to ${row.to}',
          ),
    ],
  );

  /// Nothing here comes or goes with a tick.
  _Rows _reviewRows(PreparedReview review, PreparedChoice choice) {
    final closed = choice.closed;
    final byPlace = _byPlace(review);
    // What is all protected stays out of one tap for all channels.
    bool shut(PreparedPlace place) =>
        byPlace[place.id]!.every((row) => row.reaches.any(closed.contains));
    final free = [
      for (final place in review.places)
        if (!shut(place)) place.id,
    ];
    final chosen = free.where(transfer.hasPlace).length;
    final slots = choice.effects.length;
    return [
      (_) => Builder(
        builder: (anchor) => ConsoleNavigationTile(
          label: _apart(review, choice),
          onTap:
              choice.along.isEmpty &&
                  choice.held.isEmpty &&
                  choice.kept.isEmpty &&
                  review.lacks.isEmpty
              ? null
              : () => _showRows(anchor, 'What else happens', _apartRows),
        ),
      ),
      if (!review.empty) (_) => _title('What'),
      for (final part in review.parts)
        if (part == PreparedPart.effects)
          (_) => _with(
            ConsoleCheckRow(
              label: part.label,
              checked: slots == 0
                  ? false
                  : slots == review.effects.length
                  ? true
                  : null,
              onTap: () => transfer.flipPart(part),
              marks: [_count(review.inPart(part))],
            ),
            label: 'Choose effects',
            onOpen: (anchor) => _showRows(anchor, 'Effects', _effectRows),
          )
        else
          (_) => ConsoleCheckRow(
            label: part.label,
            checked: transfer.hasPart(part),
            onTap: () => transfer.flipPart(part),
            marks: [_count(review.inPart(part))],
          ),
      (_) => _title('Protected'),
      if (transfer.protected.isEmpty)
        (_) => _line(
          transfer.protects
              ? 'No protected channel would change.'
              : 'No channel is protected. A show in Scenes can protect some.',
        ),
      for (final strip in transfer.protected)
        (_) => ConsoleCheckRow(
          label: 'Change ${strip.label}',
          checked: transfer.isOpened(strip),
          onTap: () => transfer.flipProtected(strip),
          marks: const [_shield],
        ),
      if (review.places.isNotEmpty) (_) => _title('Channels'),
      if (review.places.length > 1)
        (_) => ConsoleCheckRow(
          label: 'All',
          semanticLabel: 'All channels',
          checked: free.isNotEmpty && chosen == free.length
              ? true
              : chosen == 0
              ? false
              : null,
          onTap: free.isEmpty
              ? null
              : () => transfer.setPlaces(free, chosen != free.length),
        ),
      for (final place in review.places)
        (_) => _with(
          ConsoleCheckRow(
            label: place.label,
            semanticLabel: shut(place) ? '${place.label}, protected' : null,
            checked: !shut(place) && transfer.hasPlace(place.id),
            onTap: shut(place) ? null : () => transfer.flipPlace(place.id),
            marks: [
              if (byPlace[place.id]!.any((row) => row.reaches.isNotEmpty))
                _shield,
              _count(byPlace[place.id]!.length),
            ],
          ),
          label: 'Changes of ${place.label}',
          onOpen: (anchor) => _showChanges(anchor, place),
        ),
    ];
  }

  /// What goes along and what stays behind, in one line.
  static String _apart(PreparedReview review, PreparedChoice choice) {
    final along = choice.along.length;
    final behind = choice.held.length + choice.kept.length;
    final parts = [
      if (along > 0) along == 1 ? '1 goes along' : '$along go along',
      if (behind > 0) behind == 1 ? '1 is not sent' : '$behind are not sent',
    ];
    return parts.isNotEmpty
        ? parts.join(', ')
        : review.lacks.isNotEmpty
        ? 'Not all of it fits this mixer'
        : 'All that is chosen can be sent';
  }

  _Rows _apartRows(PreparedReview review) {
    final choice = transfer.choice(review);
    return [
      if (choice.along.isNotEmpty) ...[
        (_) => _title('Goes along'),
        (_) => _line('What is chosen needs these too.'),
        for (final row in choice.along)
          (_) => _line(_name(row), value: '${row.from} to ${row.to}'),
      ],
      if (choice.held.isNotEmpty || choice.kept.isNotEmpty) ...[
        (_) => _title('Not sent'),
        for (final (:row, :needs, :why) in choice.held)
          (_) => _line(
            _name(row),
            value:
                'Needs ${needs.place == row.place ? needs.setting : _name(needs)}, '
                'which ${why.words}',
          ),
        for (final row in choice.kept)
          (_) => _line(
            _name(row),
            value: 'Changes ${_keptBy(row, choice.closed)}, protected',
          ),
      ],
      if (review.lacks.isNotEmpty) ...[
        (_) => _title('Not on this mixer'),
        for (final text in review.lacks) (_) => _line(text),
      ],
    ];
  }

  _Rows _effectRows(PreparedReview review) {
    final closed = transfer.closed;
    return [
      for (final row in review.effects) ...[
        (_) {
          final kept = row.reaches.any(closed.contains);
          return ConsoleCheckRow(
            label: 'Effect ${row.slot}',
            semanticLabel: kept
                ? 'Effect ${row.slot}, used by a protected channel'
                : null,
            checked: !kept && transfer.hasSlot(row.slot),
            onTap: kept ? null : () => transfer.flipSlot(row.slot),
            marks: [if (row.reaches.isNotEmpty) _shield],
          );
        },
        (_) => _line(_effect(row), value: _heard(row)),
      ],
    ];
  }

  /// The names of what a change reaches and nobody opened.
  String _keptBy(PreparedDifference row, Set<String> closed) => [
    for (final strip in transfer.protected)
      if (strip.keys.any(
        (key) => closed.contains(key) && row.reaches.contains(key),
      ))
        strip.label,
  ].join(', ');

  _Rows _backRows(PreparedReview review) {
    final byPlace = _byPlace(review);
    return [
      (_) => _line('What was changed on the mixer since then stays.'),
      if (review.effects.isNotEmpty) (_) => _title('Effects'),
      for (final row in review.effects)
        (_) => _line('Effect ${row.slot}: ${_effect(row)}', value: _heard(row)),
      if (review.places.isNotEmpty) (_) => _title('Channels'),
      for (final place in review.places)
        (_) => _with(
          _line(place.label, value: preparedChanges(byPlace[place.id]!.length)),
          label: 'Changes of ${place.label}',
          onOpen: (anchor) => _showChanges(anchor, place),
        ),
    ];
  }

  _Rows _resultRows() {
    final outcome = transfer.outcome;
    if (transfer.writing || outcome == null) {
      return [
        (_) => _line('What gets louder is sent last.'),
        (_) => _line(
          'Faders and mutes work meanwhile. They stay as you set them.',
        ),
      ];
    }
    return [
      (_) => _line(transfer.undoLimit),
      if (outcome.overrode > 0)
        (_) => _line(
          outcome.overrode == 1
              ? 'Somebody else was working on 1 of the channels.'
              : 'Others were working on ${outcome.overrode} of the channels.',
        ),
      for (final MapEntry(key: reason, value: rows)
          in outcome.missing.entries) ...[
        (_) => _title(reason),
        for (final text in rows) (_) => _line(text),
      ],
    ];
  }
}
