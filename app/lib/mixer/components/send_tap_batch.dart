import 'package:material_ui/material_ui.dart';

import '../../core/send_tap_batch.dart';
import '../../ui/console.dart';
import '../design.dart';

Future<void> showSendTaps(BuildContext context, SendTapStore store, SendTapMenu menu) async {
  var active = menu;
  var closed = false;
  bool adopt(SendTapMenu next) {
    if (closed) return false;
    active = next;
    return true;
  }

  try {
    if (!store.sendTapsCurrent(menu)) return;
    await showConsoleDialog<void>(context,
      barrierDismissible: false,
      builder: (_) => _TapDialog(store, menu, adopt),
    );
  } finally {
    closed = true;
    store.closeSendTaps(active);
  }
}

class _TapDialog extends StatefulWidget {
  final SendTapStore store;
  final SendTapMenu menu;
  final bool Function(SendTapMenu) adopt;
  const _TapDialog(this.store, this.menu, this.adopt);

  @override
  State<_TapDialog> createState() => _TapDialogState();
}

class _TapDialogState extends State<_TapDialog> {
  late SendTapMenu menu = widget.menu;
  Set<String> get all => {for (final input in menu.editable) input.members.first};
  late final selected = {...all};
  SendTapReview? review;
  static const _changedMix = SendTapException('Mix changed. Open it again.');
  SendTapException? warning;
  int? lastTap;
  bool reading = false, applying = false, stopping = false, done = false;

  @override
  void initState() {
    super.initState();
    widget.store.addListener(_changed);
  }

  void _changed() {
    if (!reading &&
        !applying &&
        !done &&
        (warning == null || warning!.canRefresh) &&
        !widget.store.sendTapsCurrent(menu)) {
      setState(() => warning = _changedMix);
    }
  }

  @override
  void dispose() {
    widget.store.removeListener(_changed);
    super.dispose();
  }

  Future<void> _choose(BuildContext anchor) async {
    final tap = await showAnchoredMenu<int>(anchor, [
      for (final choice in menu.choices.entries)
        PopupMenuItem(value: choice.key, child: Text(choice.value)),
    ]);
    if (tap != null) await _read(tap);
  }

  void _back() {
    widget.store.clearSendTapReview(menu);
    setState(() => review = null);
  }

  Future<void> _read(int tap, {bool refresh = false}) async {
    if (!mounted ||
        reading ||
        applying ||
        done ||
        stopping ||
        selected.isEmpty ||
        (refresh ? warning?.canRefresh != true : warning != null)) {
      return;
    }
    final store = widget.store;
    final adopt = widget.adopt;
    setState(() {
      reading = true;
      lastTap = tap;
      review = null;
    });
    try {
      if (refresh) {
        // Reinspect the same mixer before reusing any selection. Closing
        // while the read is in flight must also retire its replacement.
        final next = await store.inspectSendTaps(refreshing: menu);
        if (next == null) throw _changedMix;
        if (!mounted || !adopt(next)) {
          store.closeSendTaps(next);
          return;
        }
        if (!menu.sameLayout(next) || !store.sendTapsCurrent(next)) throw _changedMix;
        menu = next;
        if (!all.containsAll(selected)) throw _changedMix;
      }
      final next = await store.previewSendTaps(menu, Set.unmodifiable(selected), tap);
      if (!mounted) return;
      if (!store.sendTapsCurrent(menu)) throw _changedMix;
      setState(() {
        review = next;
        warning = null;
      });
      next.expired.then((_) {
        if (mounted && identical(review, next) && !done && !applying && warning == null) {
          setState(() => warning = const SendTapException.reread('Review expired.'));
        }
      });
    } on SendTapException catch (e) {
      _warn(e);
    } finally {
      if (mounted) setState(() => reading = false);
    }
  }

  Future<void> _apply(SendTapReview item) async {
    if (reading || applying || item != review || item.changes == 0 || warning != null || done) {
      return;
    }
    setState(() => applying = true);
    try {
      await widget.store.applySendTaps(item);
      if (mounted) setState(() => done = true);
    } on SendTapException catch (e) {
      _warn(e);
    } finally {
      if (mounted) setState(() => applying = false);
    }
  }

  void _warn(SendTapException issue) {
    if (!mounted) return;
    if (issue.canRefresh) {
      if (stopping) {
        issue = const SendTapException('Stopped before changes.');
      } else if (!widget.store.sendTapsCurrent(menu)) {
        issue = _changedMix;
      }
    }
    setState(() => warning = issue);
  }

  void _stop() {
    if (!applying || stopping) return;
    setState(() => stopping = true);
    widget.store.stopSendTaps(review!);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final item = review;
    final summary = done || warning != null;
    final reread = warning?.canRefresh == true && !stopping ? lastTap : null;
    final eligible = all;
    // Inputs without a tap point to choose are left out.
    final rows = [
      for (final input in item?.inputs ?? menu.inputs)
        if (eligible.contains(input.members.first) ||
            item?.blocked[input.members.first] != null)
          input,
    ];
    final changes = item?.changes ?? 0;
    final count = changes == 1 ? '1 change' : '$changes changes';
    return PopScope(
      canPop: !applying,
      child: ConsoleToolPanel(
        title: menu.title,
        maxWidth: 428,
        busy: reading || applying,
        leading: item != null && !summary && !applying
            ? ConsoleIconButton(
                label: 'Edit selection',
                onPressed: _back,
                child: const Icon(Icons.arrow_back),
              )
            : null,
        end: applying
            ? ConsoleButton(
                label: 'Stop',
                icon: Icons.stop_rounded,
                variant: ConsoleButtonVariant.quiet,
                accent: p.amber,
                onPressed: stopping ? null : _stop,
              )
            : null,
        endAir: applying ? 0 : AppDesign.keyAir,
        keys: [
          if (summary) ...[
            if (reread != null)
              ConsoleKey(
                expand: true,
                label: 'Read again',
                onPressed: reading ? null : () => _read(reread, refresh: true),
              ),
          ] else if (item == null)
            Builder(
              builder: (anchor) => ConsoleKey(
                expand: true,
                label: 'Set pre/post',
                trailing: const ConsoleSelectArrow(),
                unavailableReason: selected.isEmpty
                    ? 'Choose inputs first'
                    : null,
                onPressed: reading || selected.isEmpty
                    ? null
                    : () => _choose(anchor),
              ),
            )
          else if (changes > 0)
            ConsoleKey(
              expand: true,
              label: item.needsMute ? 'Mute & apply $count' : 'Apply $count',
              on: true,
              tone: ConsoleKeyTone.accent,
              onPressed: applying ? null : () => _apply(item),
            ),
        ],
        children: [
          if (summary)
            ConsoleSections(
              children: [
                ConsolePanelNote(
                  !done
                      ? warning!.message
                      : menu.live
                      ? '$changes updated'
                      : '$changes updated · Mix muted',
                  icon: done
                      ? Icons.check_circle_outline
                      : Icons.warning_amber_rounded,
                  tone: done ? ConsoleTextTone.accent : ConsoleTextTone.warning,
                ),
              ],
            )
          else ...[
            Flexible(
              child: ConsoleSections(
                children: [
                  if (item == null) ConsolePanelNote('Now ${menu.present}'),
                  if (item == null)
                    ConsoleCheckRow(
                      label: 'Select all',
                      checked: selected.length == eligible.length
                          ? true
                          : selected.isEmpty
                          ? false
                          : null,
                      onTap: reading
                          ? null
                          : () => setState(() {
                              if (selected.length == eligible.length) {
                                selected.clear();
                              } else {
                                selected.addAll(eligible);
                              }
                            }),
                      marks: [
                        ConsoleText(
                          '${selected.length} / ${eligible.length}',
                          role: ConsoleTextRole.caption,
                          tone: ConsoleTextTone.muted,
                        ),
                      ],
                    ),
                  Flexible(
                    child: ConsoleMoreBelow(
                      surface: p.well,
                      child: ListView.separated(
                        key: ValueKey(item),
                        shrinkWrap: true,
                        padding: EdgeInsets.zero,
                        itemCount: rows.length,
                        separatorBuilder: (_, _) => const ConsoleSectionLine(),
                        itemBuilder: (context, i) {
                          final input = rows[i];
                          final key = input.members.first;
                          final checked = selected.contains(key);
                          final available =
                              eligible.contains(key) &&
                              item?.blocked[key] == null;
                          return _TapLine(
                            input: input,
                            checked: checked,
                            available: available,
                            blocked: item?.blocked[key],
                            after: item != null && item.changesInput(input)
                                ? menu.choices[item.tap]
                                : null,
                            editing: item == null,
                            onToggle: reading || item != null || !available
                                ? null
                                : () => setState(() {
                                    if (checked) {
                                      selected.remove(key);
                                    } else {
                                      selected.add(key);
                                    }
                                  }),
                          );
                        },
                      ),
                    ),
                  ),
                ],
              ),
            ),
            if (item != null)
              ConsoleSections(
                children: [
                  ConsolePanelNote(
                    changes == 0
                        ? 'No changes'
                        : menu.live
                        ? [
                            'The mix stays open, so it can get louder.',
                            if (menu.also.isNotEmpty)
                              'Also changes ${menu.also.join(', ')}.',
                          ].join(' ')
                        : item.needsMute
                        ? 'The mix is muted first and stays muted'
                        : 'The mix stays muted',
                    icon: changes == 0
                        ? null
                        : menu.live
                        ? Icons.volume_up_outlined
                        : Icons.volume_off_outlined,
                    tone: changes == 0
                        ? ConsoleTextTone.muted
                        : ConsoleTextTone.warning,
                  ),
                ],
              ),
          ],
        ],
      ),
    );
  }
}

class _TapLine extends StatelessWidget {
  final SendTapInput input;
  final bool checked, available, editing;
  final String? after, blocked;
  final VoidCallback? onToggle;
  const _TapLine({
    required this.input,
    required this.checked,
    required this.available,
    required this.editing,
    this.after,
    this.blocked,
    this.onToggle,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Semantics(
      container: true,
      checked: editing && available ? checked : null,
      enabled: editing ? onToggle != null : null,
      child: InkWell(
        onTap: onToggle,
        child: Container(
          constraints: const BoxConstraints(minHeight: AppDesign.controlHeight),
          padding: const EdgeInsets.symmetric(
            horizontal: AppDesign.spaceMd,
            vertical: AppDesign.spaceXs,
          ),
          child: Row(
            children: [
              if (editing || !available) ...[
                Icon(
                  !available
                      ? Icons.warning_amber
                      : checked
                      ? Icons.check_box
                      : Icons.check_box_outline_blank,
                  size: AppDesign.iconSize,
                  color: !available
                      ? p.amber
                      : checked
                      ? p.accent
                      : p.mutedText,
                  semanticLabel: !available ? 'Excluded' : null,
                ),
                const SizedBox(width: AppDesign.spaceSm),
              ],
              Expanded(
                flex: 5,
                child: Text(
                  input.label,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: mixerType(
                    context,
                    14,
                    weight: FontWeight.w600,
                    color: available && checked ? p.text : p.mutedText,
                  ),
                ),
              ),
              if (input.members.length > 1)
                Icon(Icons.link, semanticLabel: 'Linked inputs', size: AppDesign.removeIconSize, color: p.accent),
              const SizedBox(width: AppDesign.spaceSm),
              Expanded(
                flex: editing ? 3 : 6,
                child: Align(
                  alignment: Alignment.centerRight,
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text(
                          blocked ?? input.current,
                          style: mixerType(context, 14, color: p.mutedText),
                        ),
                        if (after != null) ...[
                          Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: AppDesign.spaceXs,
                            ),
                            child: Icon(
                              Icons.arrow_forward,
                              semanticLabel: 'to',
                              color: p.accent,
                              size: AppDesign.removeIconSize,
                            ),
                          ),
                          Text(
                            after!,
                            style: mixerType(context, 14, weight: FontWeight.w600, color: p.accent),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
