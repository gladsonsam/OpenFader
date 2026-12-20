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
    await showDialog<void>(
      context: context,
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
  static const _changedMix = SendTapException('Mix changed. Reopen tap points.');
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
    final rows = item?.inputs ?? menu.inputs;
    final summary = done || warning != null;
    final reread = warning?.canRefresh == true && !stopping ? lastTap : null;
    final eligible = all;
    final changes = item?.changes ?? 0;
    final count = changes == 1 ? '1 change' : '$changes changes';
    return PopScope(
      canPop: !applying,
      child: Dialog(
        backgroundColor: p.panel,
        shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
        insetPadding: const EdgeInsets.all(16),
        clipBehavior: Clip.antiAlias,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 428, maxHeight: 560),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                children: [
                  if (item != null && !summary && !applying)
                    IconButton(
                      tooltip: 'Edit selection',
                      onPressed: _back,
                      icon: const Icon(Icons.arrow_back),
                    )
                  else
                    const SizedBox(width: 16),
                  Expanded(
                    child: Semantics(
                      container: true,
                      header: true,
                      child: Text(
                        menu.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: mixerType(context, 17, weight: FontWeight.w600),
                      ),
                    ),
                  ),
                  if (item != null && !applying && !summary)
                    Icon(
                      item.muted ? Icons.volume_off_rounded : Icons.volume_up_rounded,
                      semanticLabel: item.muted ? 'Mix muted' : 'Mix unmuted',
                      size: 18,
                      color: item.muted ? p.amber : p.text,
                    ),
                  if (applying)
                    TextButton.icon(
                      style: TextButton.styleFrom(foregroundColor: p.amber),
                      onPressed: stopping ? null : _stop,
                      icon: const Icon(Icons.stop_rounded, size: 20),
                      label: const Text('Stop'),
                    )
                  else
                    IconButton(
                      tooltip: 'Close',
                      onPressed: () => Navigator.pop(context),
                      icon: const Icon(Icons.close),
                    ),
                ],
              ),
              if (reading || applying)
                LinearProgressIndicator(minHeight: 2, color: p.accent)
              else
                Divider(color: p.line, height: 1),
              if (summary)
                Flexible(
                  child: SingleChildScrollView(
                    padding: const EdgeInsets.all(24),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              done ? Icons.check_circle_outline : Icons.warning_amber_rounded,
                              color: done ? p.accent : p.amber,
                            ),
                            const SizedBox(width: 10),
                            Flexible(
                              child: Semantics(
                                container: true,
                                liveRegion: true,
                                child: Text(
                                  done ? '$changes updated · Mix muted' : warning!.message,
                                  style: mixerType(context, 15),
                                ),
                              ),
                            ),
                          ],
                        ),
                        if (reread != null)
                          TextButton.icon(
                            onPressed: reading ? null : () => _read(reread, refresh: true),
                            icon: const Icon(Icons.refresh, size: 18),
                            label: const Text('Read again'),
                          ),
                      ],
                    ),
                  ),
                )
              else ...[
                Flexible(
                  child: ListView.builder(
                    key: ValueKey(item),
                    shrinkWrap: true,
                    itemCount: rows.length,
                    itemBuilder: (context, i) {
                      final input = rows[i];
                      final key = input.members.first;
                      final checked = selected.contains(key);
                      final available = eligible.contains(key) && item?.blocked[key] == null;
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
                Divider(color: p.line, height: 1),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                  child: Row(
                    children: [
                      if (item == null) ...[
                        Expanded(
                          child: Semantics(
                            container: true,
                            child: TextButton.icon(
                              style: TextButton.styleFrom(alignment: Alignment.centerLeft),
                              onPressed: reading
                                  ? null
                                  : () => setState(() {
                                      if (selected.length == eligible.length) {
                                        selected.clear();
                                      } else {
                                        selected.addAll(eligible);
                                      }
                                    }),
                              icon: Icon(
                                selected.isEmpty
                                    ? Icons.check_box_outline_blank
                                    : selected.length == eligible.length
                                    ? Icons.check_box
                                    : Icons.indeterminate_check_box,
                                size: 18,
                                semanticLabel: selected.length == eligible.length
                                    ? 'Deselect all'
                                    : 'Select all',
                              ),
                              label: FittedBox(
                                fit: BoxFit.scaleDown,
                                child: Text(
                                  '${selected.length} selected',
                                  semanticsLabel:
                                      '${selected.length} of ${eligible.length} selected',
                                ),
                              ),
                            ),
                          ),
                        ),
                        Semantics(
                          container: true,
                          child: PopupMenuButton<int>(
                            enabled: !reading && selected.isNotEmpty,
                            tooltip: 'Choose tap point',
                            color: p.panel,
                            popUpAnimationStyle: AnimationStyle.noAnimation,
                            onSelected: _read,
                            itemBuilder: (_) => [
                              for (final choice in menu.choices.entries)
                                PopupMenuItem<int>(
                                  height: 48,
                                  value: choice.key,
                                  child: Text(choice.value),
                                ),
                            ],
                            child: Container(
                              height: 44,
                              padding: const EdgeInsets.symmetric(horizontal: 12),
                              decoration: BoxDecoration(
                                color: p.selected,
                                borderRadius: AppDesign.radius,
                              ),
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Text(
                                    'Tap point',
                                    style: mixerType(
                                      context,
                                      15,
                                      color: selected.isEmpty ? p.mutedText : p.accent,
                                      weight: FontWeight.w600,
                                    ),
                                  ),
                                  Icon(
                                    Icons.expand_more,
                                    size: 18,
                                    color: selected.isEmpty ? p.mutedText : p.accent,
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ] else ...[
                        Expanded(
                          child: Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 6),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Text(
                                  changes == 0 ? 'No changes' : count,
                                  style: mixerType(context, 14, color: p.text),
                                ),
                                if (changes > 0)
                                  Text(
                                    'Stays muted',
                                    style: mixerType(context, 12, color: p.amber),
                                  ),
                              ],
                            ),
                          ),
                        ),
                        if (changes > 0)
                          Flexible(
                            flex: 2,
                            fit: FlexFit.loose,
                            child: Semantics(
                              container: true,
                              child: FilledButton.icon(
                                style: FilledButton.styleFrom(
                                  minimumSize: const Size(0, 44),
                                  backgroundColor: item.needsMute ? p.amber : p.accent,
                                  foregroundColor: p.onAccent,
                                ),
                                onPressed: applying ? null : () => _apply(item),
                                icon: Icon(
                                  item.needsMute ? Icons.volume_off_rounded : Icons.check,
                                  size: 18,
                                ),
                                label: FittedBox(
                                  fit: BoxFit.scaleDown,
                                  child: Text(item.needsMute ? 'Mute & apply' : 'Apply'),
                                ),
                              ),
                            ),
                          ),
                      ],
                    ],
                  ),
                ),
              ],
            ],
          ),
        ),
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
          constraints: const BoxConstraints(minHeight: 48),
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 4),
          decoration: BoxDecoration(
            border: Border(bottom: BorderSide(color: p.line)),
          ),
          child: Row(
            children: [
              if (editing || !available) ...[
                Icon(
                  !available
                      ? Icons.lock_outline
                      : checked
                      ? Icons.check_box
                      : Icons.check_box_outline_blank,
                  size: 18,
                  color: available && checked ? p.accent : p.mutedText,
                  semanticLabel: !available ? 'Excluded' : null,
                ),
                const SizedBox(width: 8),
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
                Icon(Icons.link, semanticLabel: 'Linked inputs', size: 16, color: p.accent),
              const SizedBox(width: 8),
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
                            padding: const EdgeInsets.symmetric(horizontal: 5),
                            child: Icon(
                              Icons.arrow_forward,
                              semanticLabel: 'to',
                              color: p.accent,
                              size: 16,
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
