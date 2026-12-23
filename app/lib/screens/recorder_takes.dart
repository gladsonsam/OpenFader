import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';
import 'recorder.dart';
import 'recorder_header.dart';

/// What the person chose in the Takes modal. The caller performs it after the
/// modal closes so progress and errors show on the recorder page.
enum RecorderTakeAction { open, importTake, export, linkSnapshot, recover }

typedef RecorderTakeChoice = ({RecorderTakeAction action, String? id});

/// Why an action is unavailable, or null while it can run.
class RecorderTakeReasons {
  const RecorderTakeReasons({
    this.open,
    this.importTake,
    this.export,
    this.linkSnapshot,
    this.recover,
  });
  final String? open, importTake, export, linkSnapshot, recover;
}

/// Saved takes in a modal. Rows come from the host, so the list reflects what
/// is on the recorder computer; capabilities that need it say why they are off.
Future<RecorderTakeChoice?> showRecorderTakes(
  BuildContext context, {
  required RecorderStore store,
  required String? currentId,
  required String Function(Map<String, dynamic>) nameOf,
  required String Function(Map<String, dynamic>) dateOf,
  required String Function(Map<String, dynamic>) durationOf,
  required RecorderTakeReasons reasons,
}) => showConsoleDialog<RecorderTakeChoice>(
  context,
  builder: (_) => _RecorderTakes(
    store: store,
    currentId: currentId,
    nameOf: nameOf,
    dateOf: dateOf,
    durationOf: durationOf,
    reasons: reasons,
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
  });
  final RecorderStore store;
  final String? currentId;
  final String Function(Map<String, dynamic>) nameOf, dateOf, durationOf;
  final RecorderTakeReasons reasons;

  @override
  State<_RecorderTakes> createState() => _RecorderTakesState();
}

class _RecorderTakesState extends State<_RecorderTakes> {
  late String? _selected = widget.currentId;

  static int _timestamp(Map<String, dynamic> t) =>
      int.tryParse(
        RegExp(r'^take-(\d+)').firstMatch('${t['id']}')?.group(1) ?? '',
      ) ??
      0;

  void _pop(RecorderTakeAction action, [String? id]) =>
      Navigator.pop(context, (action: action, id: id));

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final p = ConsolePalette.of(context);
      final reasons = widget.reasons;
      final takes = [...widget.store.takes]
        ..sort((a, b) => _timestamp(b).compareTo(_timestamp(a)));
      final selected = takes
          .where((t) => t['id'] == _selected && t['complete'] == true)
          .firstOrNull;
      return ConsoleDialog(
        title: 'Takes',
        maxWidth: 820,
        scrollable: false,
        content: SizedBox(
          width: double.maxFinite,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (reasons.open != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
                  child: ConsoleText(
                    reasons.open!,
                    role: ConsoleTextRole.caption,
                    tone: ConsoleTextTone.warning,
                  ),
                ),
              Flexible(
                child: ConsoleSections(
                  children: [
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
                                  'No saved takes on the recorder computer.',
                                  tone: ConsoleTextTone.muted,
                                ),
                              ),
                            )
                          : ListView.separated(
                              shrinkWrap: true,
                              itemCount: takes.length,
                              separatorBuilder: (_, _) => ColoredBox(
                                color: p.line,
                                child: const SizedBox(height: 1),
                              ),
                              itemBuilder: (context, index) {
                                final take = takes[index];
                                final id = take['id'] as String;
                                final complete = take['complete'] == true;
                                final current = id == _selected;
                                final date = widget.dateOf(take);
                                final tracks = recorderChannelCount(take);
                                final name = widget.nameOf(take);
                                return _TakeRow(
                                  palette: p,
                                  current: current,
                                  name: name,
                                  detail: [
                                    if (date.isNotEmpty) date,
                                    if (tracks > 0) '$tracks tracks',
                                    if (!complete) 'Recovery needed',
                                  ].join(', '),
                                  duration: complete
                                      ? widget.durationOf(take)
                                      : '',
                                  onSelect: complete
                                      ? () => setState(() => _selected = id)
                                      : null,
                                  action: complete
                                      ? ConsoleKey(
                                          label: 'Open',
                                          semanticLabel: 'Open $name',
                                          on: current,
                                          tone: ConsoleKeyTone.accent,
                                          section: true,
                                          height: _TakeRow.height,
                                          width: 96,
                                          onPressed: reasons.open == null
                                              ? () => _pop(
                                                  RecorderTakeAction.open,
                                                  id,
                                                )
                                              : null,
                                          unavailableReason: reasons.open,
                                        )
                                      : ConsoleKey(
                                          label: 'Recover',
                                          semanticLabel: 'Recover $name',
                                          section: true,
                                          height: _TakeRow.height,
                                          width: 96,
                                          onPressed: reasons.recover == null
                                              ? () => _pop(
                                                  RecorderTakeAction.recover,
                                                  id,
                                                )
                                              : null,
                                          unavailableReason: reasons.recover,
                                        ),
                                );
                              },
                            ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
        actions: [
          ConsoleKey(
            label: 'Link snapshot',
            icon: Icons.add,
            onPressed: selected != null && reasons.linkSnapshot == null
                ? () => _pop(
                    RecorderTakeAction.linkSnapshot,
                    selected['id'] as String,
                  )
                : null,
            unavailableReason: selected == null
                ? 'Select a saved take.'
                : reasons.linkSnapshot,
          ),
          ConsoleKey(
            label: 'Export',
            onPressed: selected != null && reasons.export == null
                ? () =>
                      _pop(RecorderTakeAction.export, selected['id'] as String)
                : null,
            unavailableReason: selected == null
                ? 'Select a saved take.'
                : reasons.export,
          ),
          ConsoleKey(label: 'Close', onPressed: () => Navigator.pop(context)),
        ],
      );
    },
  );
}

class _TakeRow extends StatelessWidget {
  const _TakeRow({
    required this.palette,
    required this.current,
    required this.name,
    required this.detail,
    required this.duration,
    required this.onSelect,
    required this.action,
  });
  final ConsolePalette palette;
  final bool current;
  final String name, detail, duration;
  final VoidCallback? onSelect;
  final Widget action;

  static const height = AppDesign.touchTarget + AppDesign.spaceMd;

  @override
  Widget build(BuildContext context) {
    final p = palette;
    return Semantics(
      container: true,
      selected: current,
      child: Material(
        color: current ? p.selected : p.well,
        child: ConsoleSectionRow(
          height: height,
          children: [
            Expanded(
              child: InkWell(
                onTap: onSelect,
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
                        ),
                      ),
                      ConsoleText(
                        duration,
                        role: ConsoleTextRole.parameterValue,
                      ),
                    ],
                  ),
                ),
              ),
            ),
            action,
          ],
        ),
      ),
    );
  }
}
