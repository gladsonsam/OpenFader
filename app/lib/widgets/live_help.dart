import 'package:material_ui/material_ui.dart';

import '../core/live_help.dart';
import '../core/take_check.dart';
import '../ui/console.dart';

/// Implemented by the shell over the live engine.
abstract interface class LiveHelpStore implements Listenable {
  /// What to show now.
  LiveHint? get hint;

  /// What was told, the latest first.
  List<LiveHint> get last;

  /// In seconds.
  double ageOf(LiveHint hint);

  /// Without a channel, of the main mix.
  String nameOf(int? ch);

  /// Null where nothing can be set for it.
  FixView? fixOf(LiveHint hint);

  /// Of a fix that was set here and can be undone.
  FixReceipt? doneOf(LiveHint hint);

  /// What went wrong, or null.
  Future<String?> apply(LiveHint hint, List<FixValue> values);
  Future<String?> undo(LiveHint hint);

  /// Channels nobody wants to hear about.
  Set<int> get leftAlone;
  Future<String?> leave(int ch, bool leave);

  /// Shows the channel of it.
  void open(LiveHint hint);

  /// Whether the list is open.
  void showList(bool open);
}

String _hz(double hz) => hz < 1000
    ? '${hz.round()} Hz'
    : '${(hz / 1000).toStringAsFixed(hz < 10000 ? 1 : 0)} kHz';

String _problemOf(LiveHint hint) => switch (hint.problem) {
  LiveProblem.feedback => 'Feedback near ${_hz(hint.hz!)}',
  LiveProblem.mainHot => 'Close to clipping',
  LiveProblem.clipping => 'Input clips',
  LiveProblem.mutedVoice => 'In use, but muted',
  LiveProblem.lost => 'Sound stopped suddenly',
  LiveProblem.hot => 'Input is close to clipping',
  LiveProblem.quietVoice =>
    '${hint.db.round()} dB below the other voices',
};

String _fixOf(LiveHint hint) => switch (hint.problem) {
  LiveProblem.mutedVoice => 'Unmute',
  LiveProblem.feedback => 'Cut ${hint.db.round()} dB',
  _ => 'Lower gain ${hint.db.round()} dB',
};

/// In the bar of every page once there was something to tell. It has a color
/// while that matters.
class LiveHelpButton extends StatelessWidget {
  final LiveHelpStore store;
  final EdgeInsetsGeometry margin;
  const LiveHelpButton(this.store, {super.key, this.margin = EdgeInsets.zero});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      if (store.last.isEmpty) return const SizedBox.shrink();
      final hint = store.hint;
      final palette = ConsolePalette.of(context);
      return Padding(
        padding: margin,
        child: Semantics(
          liveRegion: hint != null,
          child: Builder(
            builder: (anchor) => ConsoleIconButton(
              label: hint == null
                  ? 'Live help'
                  : 'Live help: ${store.nameOf(hint.ch)}, ${_problemOf(hint)}',
              filled: true,
              onPressed: () => showAnchoredPopover<void>(
                anchor,
                (_) => _LiveHelpList(store),
                label: 'Live help',
              ),
              child: Icon(
                hint == null
                    ? Icons.hearing
                    : Icons.notification_important_outlined,
                size: AppDesign.iconSize,
                color: hint == null ? palette.mutedText : palette.amber,
              ),
            ),
          ),
        ),
      );
    },
  );
}

class _LiveHelpList extends StatefulWidget {
  final LiveHelpStore store;
  const _LiveHelpList(this.store);

  @override
  State<_LiveHelpList> createState() => _LiveHelpListState();
}

class _LiveHelpListState extends State<_LiveHelpList> {
  LiveHelpStore get _store => widget.store;
  bool _busy = false;
  String? _problem;

  /// A new one comes below the others while the list is open, so that no key
  /// moves under a finger.
  late final _shown = [..._store.last];

  @override
  void initState() {
    super.initState();
    _store.showList(true);
  }

  @override
  void dispose() {
    _store.showList(false);
    super.dispose();
  }

  Future<void> _do(Future<String?> Function() action) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _problem = null;
    });
    final problem = await action();
    if (!mounted) return;
    setState(() {
      _busy = false;
      _problem = problem;
    });
  }

  String _when(LiveHint hint) {
    final minutes = _store.ageOf(hint) ~/ 60;
    return minutes < 1
        ? _problemOf(hint)
        : '${_problemOf(hint)}, $minutes min ago';
  }

  Widget? _fixKey(LiveHint hint) {
    if (_store.doneOf(hint) != null) {
      return ConsoleKey(
        label: 'Undo',
        semanticLabel: 'Undo ${_fixOf(hint)}, ${_store.nameOf(hint.ch)}',
        section: true,
        onPressed: _busy ? null : () => _do(() => _store.undo(hint)),
      );
    }
    final view = _store.fixOf(hint);
    if (view == null) return null;
    return ConsoleKey(
      label: view is FixIsSet ? 'Already set' : _fixOf(hint),
      semanticLabel: '${_fixOf(hint)}, ${_store.nameOf(hint.ch)}',
      section: true,
      onPressed: _busy || view is! FixReady
          ? null
          : () => _do(() => _store.apply(hint, view.values)),
      unavailableReason: switch (view) {
        FixBlocked(:final reason) => reason,
        FixWaits() => 'The channel is read. Try again.',
        FixIsSet() => 'The mixer has this already.',
        FixReady() => null,
      },
    );
  }

  Widget _hint(LiveHint hint) {
    final name = _store.nameOf(hint.ch);
    final fix = _fixKey(hint);
    return ConsoleSections(
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: Padding(
                padding: AppDesign.panelPadding,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: AppDesign.spaceXs,
                  children: [
                    ConsoleText(
                      name,
                      role: ConsoleTextRole.sectionTitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    ConsoleText(
                      _when(hint),
                      tone: identical(hint, _store.hint)
                          ? ConsoleTextTone.warning
                          : ConsoleTextTone.muted,
                    ),
                  ],
                ),
              ),
            ),
            if (hint.ch case final ch?)
              ConsoleMoreKey(
                label: 'More for $name',
                actions: [
                  ConsoleMoreAction(
                    'Not for this channel',
                    Icons.notifications_off_outlined,
                    (_) => _do(() => _store.leave(ch, true)),
                  ),
                ],
              ),
          ],
        ),
        ConsoleSectionRow(
          children: [
            if (fix != null) Expanded(child: fix),
            Expanded(
              child: ConsoleKey(
                label: 'Open',
                semanticLabel: 'Open $name',
                section: true,
                onPressed: () {
                  Navigator.pop(context);
                  _store.open(hint);
                },
              ),
            ),
          ],
        ),
      ],
    );
  }

  Widget _left(int ch) {
    final name = _store.nameOf(ch);
    return ConsoleSectionRow(
      children: [
        Expanded(
          child: Align(
            alignment: Alignment.centerLeft,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppDesign.spaceMd,
              ),
              child: ConsoleText(
                '$name, left alone',
                tone: ConsoleTextTone.muted,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ),
        ),
        ConsoleKey(
          label: 'Include',
          semanticLabel: 'Include $name',
          section: true,
          width: AppDesign.touchTarget * 2,
          onPressed: _busy ? null : () => _do(() => _store.leave(ch, false)),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _store,
    builder: (context, _) {
      final left = _store.leftAlone;
      if (_store.last.isEmpty) _shown.clear();
      _shown.addAll(
        _store.last.reversed.where((hint) => !_shown.contains(hint)).toList(),
      );
      final rows = [
        for (final hint in _shown)
          if (!left.contains(hint.ch)) _hint(hint),
        if (left.isNotEmpty)
          ConsoleSections(
            children: [for (final ch in left.toList()..sort()) _left(ch)],
          ),
      ];
      return ConsoleToolPanelBody(
        title: 'Live help',
        busy: _busy,
        children: [
          if (_problem case final problem?)
            ConsoleText(problem, tone: ConsoleTextTone.danger),
          Flexible(
            child: ListView.separated(
              shrinkWrap: true,
              padding: EdgeInsets.zero,
              itemCount: rows.length,
              separatorBuilder: (_, _) =>
                  const SizedBox(height: AppDesign.spaceMd),
              itemBuilder: (_, index) => rows[index],
            ),
          ),
        ],
      );
    },
  );
}
