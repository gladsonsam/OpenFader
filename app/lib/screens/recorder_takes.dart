import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';
import 'recorder_header.dart';
import 'recorder_mouse.dart';

/// What the person chose in the Takes modal. The caller performs it after the
/// modal closes so progress and errors show on the recorder page.
/// When a take was begun, to put them in order. 0 where its name does not tell.
int recorderTakeTime(Map<String, dynamic> take) =>
    int.tryParse(
      RegExp(r'^take-(\d+)').firstMatch('${take['id']}')?.group(1) ?? '',
    ) ??
    0;

enum RecorderTakeAction {
  open,
  importTake,
  export,
  linkSnapshot,
  recover,
  rename,
  check,
  mix,
  report,
}

typedef RecorderTakeChoice = ({RecorderTakeAction action, String? id});

/// Why an action has to wait, or null while it can run.
class RecorderTakeReasons {
  const RecorderTakeReasons({
    this.open,
    this.importTake,
    this.export,
    this.linkSnapshot,
    this.recover,
    this.rename,
    this.check,
  });
  final String? open, importTake, export, linkSnapshot, recover, rename, check;
}

/// Saved takes in a modal. Rows come from the host, so the list reflects what
/// is on the recorder computer. What only that computer can do is left out here.
Future<RecorderTakeChoice?> showRecorderTakes(
  BuildContext context, {
  required RecorderStore store,
  required String? currentId,
  required String Function(Map<String, dynamic>) nameOf,
  required String Function(Map<String, dynamic>) dateOf,
  required String Function(Map<String, dynamic>) durationOf,
  required RecorderTakeReasons reasons,
  required bool transfers,
  required bool snapshots,
  required bool recovers,
  required bool checks,
  required bool mixes,
  required bool reports,
}) => showConsoleDialog<RecorderTakeChoice>(
  context,
  builder: (_) => _RecorderTakes(
    store: store,
    currentId: currentId,
    nameOf: nameOf,
    dateOf: dateOf,
    durationOf: durationOf,
    reasons: reasons,
    transfers: transfers,
    snapshots: snapshots,
    recovers: recovers,
    checks: checks,
    mixes: mixes,
    reports: reports,
  ),
);

class _RecorderTakes extends StatefulWidget {
  const _RecorderTakes({
    required this.store,
    required this.currentId,
    required this.nameOf,
    required this.dateOf,
    required this.durationOf,
    required this.reasons,
    required this.transfers,
    required this.snapshots,
    required this.recovers,
    required this.checks,
    required this.mixes,
    required this.reports,
  });
  final RecorderStore store;
  final String? currentId;
  final String Function(Map<String, dynamic>) nameOf, dateOf, durationOf;
  final RecorderTakeReasons reasons;

  /// Whether audio files, mixer snapshots and recovery exist on this device.
  final bool transfers, snapshots, recovers;

  /// Whether the recorder can listen for problems, and tell how a take went.
  final bool checks, reports;

  /// Whether it can work out a mix.
  final bool mixes;

  @override
  State<_RecorderTakes> createState() => _RecorderTakesState();
}

class _RecorderTakesState extends State<_RecorderTakes> {
  late String? _selected = widget.currentId;

  void _pop(RecorderTakeAction action, [String? id]) =>
      Navigator.pop(context, (action: action, id: id));

  DateTime? _clicked;

  /// A second click opens the take.
  void _select(String id) {
    final now = DateTime.now();
    final again =
        id == _selected &&
        now.difference(_clicked ?? DateTime(0)) < recorderDoubleClick;
    _clicked = again ? null : now;
    if (again && widget.reasons.open == null) {
      _pop(RecorderTakeAction.open, id);
    } else {
      setState(() => _selected = id);
    }
  }

  void _menu(BuildContext row, String id, Offset at) {
    setState(() => _selected = id);
    final reasons = widget.reasons;
    ConsoleMoreAction action(
      String label,
      IconData icon,
      RecorderTakeAction does,
      String? reason,
    ) => ConsoleMoreAction(
      label,
      icon,
      (_) => _pop(does, id),
      unavailableReason: reason,
    );
    showConsoleMore(row, [
      action('Open', Icons.folder_open, RecorderTakeAction.open, reasons.open),
      if (widget.checks)
        action(
          'Check channels',
          Icons.troubleshoot,
          RecorderTakeAction.check,
          reasons.check,
        ),
      if (widget.mixes)
        action(
          'Build my mix',
          Icons.tune,
          RecorderTakeAction.mix,
          reasons.check,
        ),
      if (widget.reports)
        action(
          'Report',
          Icons.assignment_outlined,
          RecorderTakeAction.report,
          reasons.check,
        ),
      if (widget.store.canOperate)
        action(
          'Rename',
          Icons.edit_outlined,
          RecorderTakeAction.rename,
          reasons.rename,
        ),
      if (widget.snapshots)
        action(
          'Link snapshot',
          Icons.link,
          RecorderTakeAction.linkSnapshot,
          reasons.linkSnapshot,
        ),
      if (widget.transfers)
        action(
          'Export',
          Icons.file_download_outlined,
          RecorderTakeAction.export,
          reasons.export,
        ),
    ], at: at);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final p = ConsolePalette.of(context);
      final reasons = widget.reasons;
      final away = widget.store.takesAway;
      final takes = [...widget.store.takes, ...away]
        ..sort((a, b) => recorderTakeTime(b).compareTo(recorderTakeTime(a)));
      final selected = widget.store.takes
          .where((t) => t['id'] == _selected && t['complete'] == true)
          .firstOrNull;
      return ConsolePanelDialog(
        title: 'Takes',
        maxWidth: 820,
        sections: [
          if (reasons.open != null)
            Padding(
              padding: AppDesign.panelPadding,
              child: ConsoleText(
                reasons.open!,
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.warning,
              ),
            ),
          if (widget.transfers)
            ConsoleKey(
              label: 'Import take',
              icon: Icons.file_upload_outlined,
              section: true,
              onPressed: reasons.importTake == null
                  ? () => _pop(RecorderTakeAction.importTake)
                  : null,
              unavailableReason: reasons.importTake,
            ),
          Flexible(
            child: takes.isEmpty
                ? Padding(
                    padding: const EdgeInsets.all(AppDesign.spaceXl),
                    child: Center(
                      heightFactor: 1,
                      child: ConsoleText(
                        noRecorderTakes,
                        tone: ConsoleTextTone.muted,
                        textAlign: TextAlign.center,
                      ),
                    ),
                  )
                : ListView.separated(
                    shrinkWrap: true,
                    itemCount: takes.length,
                    separatorBuilder: (_, _) => const ConsoleSectionLine(),
                    itemBuilder: (context, index) {
                      final take = takes[index];
                      final id = take['id'] as String;
                      final gone = away.contains(take);
                      final complete = !gone && take['complete'] == true;
                      final current = id == _selected;
                      final state = widget.store.state;
                      final recording =
                          !gone &&
                          !complete &&
                          state['transport'] == 'recording' &&
                          state['selected_take_id'] == id;
                      final date = widget.dateOf(take);
                      final tracks = recorderChannelCount(take);
                      final name = widget.nameOf(take);
                      return _TakeRow(
                        palette: p,
                        current: current,
                        dim: gone,
                        name: name,
                        detail: [
                          if (gone)
                            'Disk not connected'
                          else if (recording)
                            'Recording'
                          else if (!complete)
                            widget.recovers
                                ? 'Cut short'
                                : 'Cut short, recover it on the computer',
                          if (date.isNotEmpty) date,
                          if (tracks > 0) '$tracks tracks',
                          if (take['manifest'] case final Map manifest)
                            ?recorderBits(manifest['capture_sample_format']),
                        ].join(', '),
                        duration: complete || gone
                            ? widget.durationOf(take)
                            : '',
                        onSelect: complete ? () => _select(id) : null,
                        onMenu: complete
                            ? (row, at) => _menu(row, id, at)
                            : null,
                        action: complete
                            ? ConsoleKey(
                                label: 'Open',
                                semanticLabel: 'Open $name',
                                section: true,
                                height: _TakeRow.heightOf(context),
                                width: 96,
                                onPressed: reasons.open == null
                                    ? () => _pop(RecorderTakeAction.open, id)
                                    : null,
                                unavailableReason: reasons.open,
                              )
                            : gone || recording || !widget.recovers
                            ? null
                            : ConsoleKey(
                                label: 'Recover',
                                semanticLabel: 'Recover $name',
                                section: true,
                                height: _TakeRow.heightOf(context),
                                width: 96,
                                onPressed: reasons.recover == null
                                    ? () => _pop(RecorderTakeAction.recover, id)
                                    : null,
                                unavailableReason: reasons.recover,
                              ),
                      );
                    },
                  ),
          ),
          if (selected != null &&
              (widget.store.canOperate ||
                  widget.checks ||
                  widget.mixes ||
                  widget.reports ||
                  widget.snapshots ||
                  widget.transfers))
            ConsoleSectionRow(
              children: [
                if (widget.checks)
                  Expanded(
                    child: ConsoleKey(
                      label: 'Check',
                      semanticLabel: 'Check channels',
                      section: true,
                      onPressed: reasons.check == null
                          ? () => _pop(
                              RecorderTakeAction.check,
                              selected['id'] as String,
                            )
                          : null,
                      unavailableReason: reasons.check,
                    ),
                  ),
                if (widget.mixes)
                  Expanded(
                    child: ConsoleKey(
                      label: 'Mix',
                      semanticLabel: 'Build my mix',
                      section: true,
                      onPressed: reasons.check == null
                          ? () => _pop(
                              RecorderTakeAction.mix,
                              selected['id'] as String,
                            )
                          : null,
                      unavailableReason: reasons.check,
                    ),
                  ),
                if (widget.reports)
                  Expanded(
                    child: ConsoleKey(
                      label: 'Report',
                      section: true,
                      onPressed: reasons.check == null
                          ? () => _pop(
                              RecorderTakeAction.report,
                              selected['id'] as String,
                            )
                          : null,
                      unavailableReason: reasons.check,
                    ),
                  ),
                if (widget.store.canOperate)
                  Expanded(
                    child: ConsoleKey(
                      label: 'Rename',
                      section: true,
                      onPressed: reasons.rename == null
                          ? () => _pop(
                              RecorderTakeAction.rename,
                              selected['id'] as String,
                            )
                          : null,
                      unavailableReason: reasons.rename,
                    ),
                  ),
                if (widget.snapshots)
                  Expanded(
                    child: ConsoleKey(
                      label: widget.mixes ? 'Snapshot' : 'Link snapshot',
                      semanticLabel: 'Link snapshot',
                      section: true,
                      onPressed: reasons.linkSnapshot == null
                          ? () => _pop(
                              RecorderTakeAction.linkSnapshot,
                              selected['id'] as String,
                            )
                          : null,
                      unavailableReason: reasons.linkSnapshot,
                    ),
                  ),
                if (widget.transfers)
                  Expanded(
                    child: ConsoleKey(
                      label: 'Export',
                      section: true,
                      onPressed: reasons.export == null
                          ? () => _pop(
                              RecorderTakeAction.export,
                              selected['id'] as String,
                            )
                          : null,
                      unavailableReason: reasons.export,
                    ),
                  ),
              ],
            ),
        ],
      );
    },
  );
}

class _TakeRow extends StatelessWidget {
  const _TakeRow({
    required this.palette,
    required this.current,
    required this.dim,
    required this.name,
    required this.detail,
    required this.duration,
    required this.onSelect,
    required this.onMenu,
    required this.action,
  });
  final ConsolePalette palette;
  final bool current, dim;
  final String name, detail, duration;
  final VoidCallback? onSelect;

  /// After a secondary click or a hold, at that place of the window.
  final void Function(BuildContext row, Offset at)? onMenu;
  final Widget? action;

  static double heightOf(BuildContext context) =>
      ConsoleSectionRow.twoLinesOf(context);

  @override
  Widget build(BuildContext context) {
    final p = palette;
    return Semantics(
      container: true,
      selected: current,
      child: DecoratedBox(
        position: DecorationPosition.foreground,
        // A line around the row shows the chosen take.
        decoration: BoxDecoration(
          border: current
              ? Border.all(color: p.selectedLine, width: p.selectedWidth)
              : null,
        ),
        child: Material(
          color: current ? p.selected : p.well,
          child: ConsoleSectionRow(
            height: heightOf(context),
            children: [
              Expanded(
                child: GestureDetector(
                  onLongPressStart: onMenu == null
                      ? null
                      : (d) => onMenu!(context, d.globalPosition),
                  child: InkWell(
                    onTap: onSelect,
                    onSecondaryTapUp: onMenu == null
                        ? null
                        : (d) => onMenu!(context, d.globalPosition),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: AppDesign.spaceMd,
                      ),
                      child: Row(
                        spacing: AppDesign.spaceMd,
                        children: [
                          Expanded(
                            child: RecorderTitle(
                              title: name,
                              detail: detail.isEmpty ? null : detail,
                              dim: dim,
                            ),
                          ),
                          ConsoleText(
                            duration,
                            role: ConsoleTextRole.parameterValue,
                            tone: dim
                                ? ConsoleTextTone.muted
                                : ConsoleTextTone.normal,
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
              ?action,
            ],
          ),
        ),
      ),
    );
  }
}
