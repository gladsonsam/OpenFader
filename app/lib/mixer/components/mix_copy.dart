import 'package:flutter/foundation.dart' show listEquals;
import 'package:material_ui/material_ui.dart';

import '../../core/mix_copy.dart';
import '../../ui/console.dart';
import '../design.dart';

Set<String> _changedKeys(List<MixCopyRow> rows) => {
  for (final row in rows)
    if (row.changes > 0) ...row.levelMembers,
};

typedef MixPresetReview = ({
  String name,
  Future<MixCopyPreview> Function() read,
});

Future<void> showMixCopy(
  BuildContext context,
  MixCopyStore store,
  MixCopyMenu menu, {
  MixPresetReview? preset,
}) => showDialog<void>(
  context: context,
  barrierDismissible: false,
  builder: (_) => _CopyDialog(store, menu, preset),
);

class _CopyDialog extends StatefulWidget {
  final MixCopyStore store;
  final MixCopyMenu menu;
  final MixPresetReview? preset;
  const _CopyDialog(this.store, this.menu, this.preset);
  @override
  State<_CopyDialog> createState() => _CopyState();
}

class _CopyState extends State<_CopyDialog> {
  String? destination, message;
  MixCopyPreview? preview;
  List<MixCopyRow> roster = const [];
  List<MixCopyObservation> observations = const [];
  Set<String> selected = const {};
  bool busy = false, copied = false, stopping = false;
  MixCopyMenu get menu => widget.menu;
  late final ValueNotifier<bool> _current;

  @override
  void initState() {
    super.initState();
    _current = ValueNotifier(widget.store.mixCopyCurrent(menu));
    widget.store.addListener(_checkScope);
    if (widget.preset != null) _read(menu.source);
  }

  void _checkScope() {
    _current.value = widget.store.mixCopyCurrent(menu);
    final item = preview;
    if (_current.value &&
        !busy &&
        !copied &&
        message == null &&
        item != null &&
        item.changes > 0 &&
        !widget.store.mixPreviewCurrent(item)) {
      setState(() => message = 'Review expired.');
    }
  }

  @override
  void dispose() {
    widget.store.removeListener(_checkScope);
    _current.dispose();
    super.dispose();
  }

  Future<void> _read(String key, {Set<String>? strips}) async {
    if (busy) return;
    widget.store.clearMixPreview(menu);
    setState(() {
      destination = key;
      observations = const [];
      preview = null;
      message = null;
      if (strips == null) roster = const [];
      selected = strips ?? const {};
      busy = strips == null || strips.isNotEmpty;
    });
    if (!busy) return;
    try {
      final result =
          await (widget.preset?.read() ??
              widget.store.previewMixCopy(menu, key, strips: strips));
      if (!mounted) return;
      if (strips != null) {
        final groups = {for (final row in roster) row.key: row.levelMembers};
        if (result.rows.any(
          (r) => !listEquals(groups[r.key], r.levelMembers),
        )) {
          widget.store.clearMixPreview(menu);
          throw const MixCopyException('Input links changed. Read again.');
        }
      }
      setState(() {
        preview = result;
        if (strips == null) {
          roster = result.rows;
          selected = _changedKeys(roster);
        }
      });
    } on MixCopyException catch (e) {
      if (mounted) setState(() => message = e.message);
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> _apply() async {
    final changes = preview;
    if (busy || copied || changes == null || changes.changes == 0) return;
    setState(() => busy = true);
    try {
      await widget.store.applyMixCopy(changes);
      if (mounted) setState(() => copied = true);
    } on MixCopyException catch (e) {
      if (mounted) {
        setState(() {
          message = e.message;
          observations = e.observations;
        });
      }
    } finally {
      if (mounted) {
        setState(() {
          busy = false;
          stopping = false;
        });
      }
    }
  }

  void _stop(MixCopyPreview active) {
    if (!busy || stopping || !identical(preview, active)) return;
    setState(() => stopping = true);
    widget.store.stopMixCopy(active);
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final item = preview;
    final target = destination;
    final applying = busy && item != null;
    return ValueListenableBuilder<bool>(
      valueListenable: _current,
      builder: (context, current, _) {
        final warning =
            message ??
            (!current && !applying && !copied
                ? 'Mix changed. Reopen the picker.'
                : null);
        final saved = widget.preset;
        final from = item?.from ?? menu.mixes[menu.source]!;
        final source = saved?.name ?? menu.shortTitle(from);
        final to = target == null ? null : item?.to ?? menu.mixes[target]!;
        Widget title(String text, String label) => Flexible(
          flex: text.length.clamp(9, 30),
          child: Tooltip(
            message: label,
            excludeFromSemantics: true,
            child: Text(
              text,
              semanticsLabel: label,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: mixerType(
                context,
                16,
                weight: FontWeight.w600,
                color: palette.text,
              ),
            ),
          ),
        );
        final changes = item?.changes ?? 0;
        final count = changes == 1 ? '1 change' : '$changes changes';
        return PopScope(
          canPop: !applying,
          child: Dialog(
            backgroundColor: palette.panel,
            shape: const RoundedRectangleBorder(
              borderRadius: AppDesign.radius,
            ),
            insetPadding: const EdgeInsets.all(16),
            clipBehavior: Clip.antiAlias,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 436, maxHeight: 570),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Padding(
                    padding: const EdgeInsets.only(left: 4, right: 4),
                    child: Row(
                      children: [
                        if (target != null &&
                            saved == null &&
                            !copied &&
                            current &&
                            !applying)
                          IconButton(
                            icon: const Icon(Icons.arrow_back),
                            tooltip: 'Choose destination',
                            onPressed: busy
                                ? null
                                : () => setState(() {
                                    destination = null;
                                    observations = const [];
                                    widget.store.clearMixPreview(menu);
                                    preview = null;
                                    roster = const [];
                                    message = null;
                                  }),
                          )
                        else
                          const SizedBox(width: 12),
                        Expanded(
                          child: Row(
                            children: [
                              title(
                                to == null ? 'Copy $source' : source,
                                to == null
                                    ? 'Copy ${menu.title(from)}'
                                    : saved?.name ?? menu.title(from),
                              ),
                              if (to != null) ...[
                                Padding(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 6,
                                  ),
                                  child: Icon(
                                    Icons.arrow_forward,
                                    size: 18,
                                    color: palette.accent,
                                  ),
                                ),
                                if (item != null &&
                                    !applying &&
                                    warning == null)
                                  Padding(
                                    padding: const EdgeInsets.only(right: 4),
                                    child: Icon(
                                      copied || item.destinationMuted
                                          ? Icons.volume_off_rounded
                                          : Icons.volume_up_rounded,
                                      semanticLabel:
                                          copied || item.destinationMuted
                                          ? 'Destination muted'
                                          : 'Destination unmuted',
                                      size: 18,
                                      color: copied || item.destinationMuted
                                          ? palette.amber
                                          : palette.text,
                                    ),
                                  ),
                                title(menu.shortTitle(to), menu.title(to)),
                              ],
                            ],
                          ),
                        ),
                        if (applying)
                          TextButton.icon(
                            onPressed: stopping ? null : () => _stop(item),
                            icon: const Icon(Icons.stop_rounded, size: 20),
                            label: const Text('Stop'),
                            style: TextButton.styleFrom(
                              foregroundColor: palette.amber,
                            ),
                          )
                        else
                          IconButton(
                            tooltip: 'Close',
                            icon: const Icon(Icons.close),
                            onPressed: () => Navigator.pop(context),
                          ),
                      ],
                    ),
                  ),
                  if (busy)
                    LinearProgressIndicator(color: palette.accent, minHeight: 2)
                  else
                    Divider(height: 1, color: palette.line),
                  if (copied || warning != null)
                    Flexible(
                      child: SingleChildScrollView(
                        padding: const EdgeInsets.all(20),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Row(
                              children: [
                                Icon(
                                  copied
                                      ? Icons.check_circle_outline
                                      : Icons.warning_amber_rounded,
                                  color: copied ? palette.accent : palette.amber,
                                ),
                                const SizedBox(width: 12),
                                Expanded(
                                  child: Semantics(
                                    liveRegion: true,
                                    child: Text(
                                      copied
                                          ? '$count verified · Destination muted'
                                          : warning!,
                                    ),
                                  ),
                                ),
                                if (!copied &&
                                    target != null &&
                                    current &&
                                    !busy)
                                  IconButton(
                                    tooltip: 'Review again',
                                    icon: const Icon(Icons.refresh),
                                    onPressed: () => _read(
                                      target,
                                      strips: saved != null || selected.isEmpty
                                          ? null
                                          : selected,
                                    ),
                                  ),
                              ],
                            ),
                            if (current && !copied)
                              for (final entry in observations)
                                _observation(context, entry),
                          ],
                        ),
                      ),
                    )
                  else if (target == null)
                    Flexible(
                      child: GridView.count(
                        padding: const EdgeInsets.all(8),
                        shrinkWrap: true,
                        crossAxisCount: 2,
                        mainAxisSpacing: 4,
                        crossAxisSpacing: 4,
                        mainAxisExtent: 54,
                        children: [
                          for (final key in menu.destinations)
                            TextButton(
                              style: TextButton.styleFrom(
                                backgroundColor: palette.well,
                                foregroundColor: palette.text,
                                shape: const RoundedRectangleBorder(
                                  borderRadius: AppDesign.radius,
                                ),
                              ),
                              onPressed: () => _read(key),
                              child: Text(
                                menu.title(menu.mixes[key]!),
                                maxLines: 2,
                                textAlign: TextAlign.center,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                        ],
                      ),
                    )
                  else if (roster.isEmpty)
                    const SizedBox(height: 80)
                  else ...[
                    Flexible(
                      child: _Deltas(
                        menu: menu,
                        roster: roster,
                        preview: item,
                        selected: selected,
                        onChanged: busy || saved != null
                            ? null
                            : (keys) => _read(target, strips: keys),
                      ),
                    ),
                    if (saved == null || busy || changes > 0)
                      Padding(
                        padding: const EdgeInsets.all(10),
                        child: SizedBox(
                          width: double.infinity,
                          child: FilledButton(
                            onPressed: busy || changes == 0 ? null : _apply,
                            child: Text(
                              stopping
                                  ? 'Stopping…'
                                  : busy
                                  ? applying
                                        ? 'Verifying…'
                                        : 'Reading…'
                                  : changes == 0
                                  ? selected.isEmpty &&
                                            roster.any((r) => r.changes > 0)
                                        ? 'Select strips'
                                        : 'No changes'
                                  : item?.needsMute == true
                                  ? saved == null
                                        ? 'Mute & copy $count'
                                        : 'Mute & apply $count'
                                  : saved == null
                                  ? 'Copy $count'
                                  : 'Apply $count',
                            ),
                          ),
                        ),
                      ),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

Widget _observation(BuildContext context, MixCopyObservation entry) {
  final p = ConsolePalette.of(context);
  final value = entry.inputs.first.after;
  final color = entry.verified ? p.accent : p.amber;
  final field = entry.pan ? 'Pan' : 'Level';
  return Padding(
    padding: const EdgeInsets.only(top: 10),
    child: Row(
      children: [
        Icon(
          entry.verified ? Icons.check : Icons.warning_amber,
          semanticLabel: entry.verified ? 'Read back' : 'Unconfirmed',
          size: 17,
          color: color,
        ),
        const SizedBox(width: 8),
        Expanded(
          child: Text(
            entry.inputs.map(_title).join(' + '),
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: mixerType(context, 14),
          ),
        ),
        const SizedBox(width: 8),
        Text(
          !entry.verified
              ? '$field · Check'
              : entry.pan
              ? 'Pan ${_value(value.pan)}'
              : _sendLevel(value.db),
          style: mixerType(context, 13, color: color),
        ),
      ],
    ),
  );
}

String _sendLevel(double? value) =>
    value == null ? 'Off' : '${_value(value)} dB';

class _Deltas extends StatelessWidget {
  final MixCopyMenu menu;
  final List<MixCopyRow> roster;
  final MixCopyPreview? preview;
  final Set<String> selected;
  final ValueChanged<Set<String>>? onChanged;
  const _Deltas({
    required this.menu,
    required this.roster,
    required this.preview,
    required this.selected,
    required this.onChanged,
  });
  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final keys = _changedKeys(roster);
    final changed = roster.where((r) => keys.contains(r.key));
    final rest = roster.where((r) => !keys.contains(r.key));
    final labels = {for (final row in roster) row.key: row.label};
    final guarded = {
      for (final row in preview?.rows ?? const <MixCopyRow>[]) row.key: row,
    };
    final all = selected.length == changed.length;
    final saved = preview?.isPreset == true;
    final restored = changed
        .where((row) => row.before.db == null && row.after.db != null)
        .length;
    final omitted = rest.where((r) => r.omissions.isNotEmpty).length;
    final summary = [
      if (omitted > 0) '$omitted skipped',
      if (rest.length > omitted) '${rest.length - omitted} unchanged',
    ];
    return ListView(
      shrinkWrap: true,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      children: [
        if (saved && restored > 0)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 8),
            child: Row(
              children: [
                Icon(Icons.volume_up_outlined, color: palette.amber, size: 17),
                const SizedBox(width: 6),
                Text(
                  restored == 1
                      ? '1 send from Off'
                      : '$restored sends from Off',
                  style: mixerType(context, 13, color: palette.amber),
                ),
              ],
            ),
          ),
        if (changed.isNotEmpty && !saved)
          Semantics(
            checked: all,
            enabled: onChanged != null,
            child: InkWell(
              onTap: onChanged == null
                  ? null
                  : () =>
                        onChanged!(all ? {} : {for (final r in changed) r.key}),
              child: SizedBox(
                height: 44,
                child: Row(
                  children: [
                    Icon(
                      all
                          ? Icons.check_box
                          : selected.isEmpty
                          ? Icons.check_box_outline_blank
                          : Icons.indeterminate_check_box,
                      size: 18,
                      color: palette.accent,
                    ),
                    const SizedBox(width: 8),
                    Text(
                      'Select all',
                      style: mixerType(context, 13, color: palette.text),
                    ),
                    const Spacer(),
                    if (omitted > 0)
                      Padding(
                        padding: const EdgeInsets.only(right: 12),
                        child: Text(
                          '$omitted skipped',
                          style: mixerType(context, 12, color: palette.amber),
                        ),
                      ),
                    Text(
                      '${selected.length} / ${changed.length}',
                      style: mixerType(context, 12, color: palette.mutedText),
                    ),
                  ],
                ),
              ),
            ),
          ),
        for (final row in changed)
          _Change(
            guarded[row.key] ?? row,
            menu,
            key: ValueKey(row.key),
            selectable: !saved,
            linked: row.levelMembers.length > 1
                ? row.levelMembers.map((key) => labels[key]!).join(' + ')
                : null,
            selected: selected.contains(row.key),
            current: guarded.containsKey(row.key),
            onTap: onChanged == null
                ? null
                : () {
                    final next = {...selected};
                    if (next.contains(row.key)) {
                      next.removeAll(row.levelMembers);
                    } else {
                      next.addAll(row.levelMembers);
                    }
                    onChanged!(next);
                  },
          ),
        if (rest.isNotEmpty)
          ExpansionTile(
            tilePadding: EdgeInsets.zero,
            title: Text(
              summary.join(' · '),
              style: mixerType(context, 13, color: palette.mutedText),
            ),
            children: [
              for (final row in rest)
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: Text(_title(row)),
                  subtitle: saved
                      ? Text(
                          [
                            _sendLevel(row.after.db),
                            if (row.after.pan != null)
                              'Pan ${_value(row.after.pan)}',
                          ].join(' · '),
                        )
                      : row.omissions.isEmpty
                      ? null
                      : Text(row.omissions.join(' · ')),
                ),
            ],
          ),
      ],
    );
  }
}

String _title(MixCopyRow row) {
  final name = row.name.trim();
  return name.isEmpty || name.toLowerCase() == row.label.toLowerCase()
      ? row.label
      : '${row.label}  $name';
}

String _value(double? value) {
  if (value == null) return '−∞';
  final rounded = value.toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '');
  return value > 0 ? '+$rounded' : rounded;
}

class _Change extends StatefulWidget {
  final bool selectable;
  final MixCopyRow row;
  final MixCopyMenu menu;
  final String? linked;
  final bool selected, current;
  final VoidCallback? onTap;
  const _Change(
    this.row,
    this.menu, {
    super.key,
    required this.selectable,
    required this.linked,
    required this.selected,
    required this.current,
    required this.onTap,
  });
  @override
  State<_Change> createState() => _ChangeState();
}

class _ChangeState extends State<_Change> {
  bool details = false;

  @override
  Widget build(BuildContext context) {
    final r = widget.row;
    final m = widget.menu;
    final p = ConsolePalette.of(context);
    final extra = [
      if (r.quantized) 'Source ${_value(r.source.db)} dB',
      if (!r.panChanged && r.after.pan != null) 'Pan ${_value(r.after.pan)}',
      if (r.before.tap != null) 'Tap · ${r.before.tap}',
      if (r.muted) 'Muted',
      ...r.omissions,
    ];
    final visible = widget.selected && widget.current;
    return Semantics(
      checked: widget.selectable ? widget.selected : null,
      enabled: widget.selectable ? widget.onTap != null : null,
      child: InkWell(
        onTap: widget.onTap,
        child: Container(
          constraints: const BoxConstraints(minHeight: 46),
          padding: const EdgeInsets.symmetric(vertical: 4),
          decoration: BoxDecoration(
            border: Border(bottom: BorderSide(color: p.line)),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  if (widget.selectable) ...[
                    Icon(
                      widget.selected
                          ? Icons.check_box
                          : Icons.check_box_outline_blank,
                      color: widget.selected ? p.accent : p.mutedText,
                      size: 18,
                    ),
                    const SizedBox(width: 8),
                  ],
                  Expanded(
                    flex: 4,
                    child: Text(
                      _title(r),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: mixerType(
                        context,
                        13,
                        color: widget.selected ? p.text : p.mutedText,
                        weight: FontWeight.w600,
                      ),
                    ),
                  ),
                  if (widget.linked != null)
                    Icon(
                      Icons.link,
                      semanticLabel: 'Linked inputs ${widget.linked}',
                      color: widget.selected ? p.accent : p.mutedText,
                      size: 15,
                    ),
                  if (r.muted)
                    Icon(Icons.volume_off_outlined, color: p.mute, size: 15),
                  const SizedBox(width: 6),
                  Expanded(
                    flex: 6,
                    child: Visibility(
                      visible: visible,
                      maintainState: true,
                      maintainAnimation: true,
                      maintainSize: true,
                      child: Column(
                        children: [
                          if (r.changes == 0)
                            Text(
                              r.omissions.firstOrNull ?? 'Unchanged',
                              style: mixerType(context, 12, color: p.mutedText),
                            ),
                          if (r.levelChanged)
                            _Delta(
                              'dB',
                              r.before.db,
                              r.after.db,
                              m.minDb,
                              m.maxDb,
                              approximate: r.quantized,
                            ),
                          if (r.panChanged && m.panRange != null)
                            _Delta(
                              'Pan',
                              r.before.pan,
                              r.after.pan,
                              m.panRange!.$1,
                              m.panRange!.$2,
                            ),
                        ],
                      ),
                    ),
                  ),
                  SizedBox(
                    width: 30,
                    height: 38,
                    child: visible
                        ? IconButton(
                            padding: EdgeInsets.zero,
                            tooltip: 'Strip details',
                            onPressed: () => setState(() => details = !details),
                            icon: Icon(
                              details ? Icons.expand_less : Icons.expand_more,
                              size: 17,
                              color: p.mutedText,
                            ),
                          )
                        : null,
                  ),
                ],
              ),
              if (details && visible)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Text(
                    [r.key, ...extra].join(' · '),
                    style: mixerType(context, 12, color: p.mutedText),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Delta extends StatelessWidget {
  final String unit;
  final double? before, after;
  final double low, high;
  final bool approximate;
  const _Delta(
    this.unit,
    this.before,
    this.after,
    this.low,
    this.high, {
    this.approximate = false,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    Widget bar(double? value, Color color) => LinearProgressIndicator(
      value: value == null ? 0 : ((value - low) / (high - low)).clamp(0.0, 1.0),
      minHeight: 3,
      backgroundColor: p.well,
      color: color,
    );
    Widget label(String text, Color color) => Expanded(
      child: FittedBox(
        fit: BoxFit.scaleDown,
        child: Text(text, style: mixerType(context, 13, color: color)),
      ),
    );
    return Semantics(
      label: '$unit from ${_value(before)} to ${_value(after)}',
      excludeSemantics: true,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 3),
        child: Row(
          children: [
            SizedBox(
              width: 25,
              child: Text(
                unit,
                style: mixerType(context, 10, color: p.mutedText),
              ),
            ),
            label(_value(before), p.mutedText),
            Expanded(
              child: Column(
                children: [
                  bar(before, p.mutedText),
                  const SizedBox(height: 2),
                  bar(after, p.accent),
                ],
              ),
            ),
            label('${approximate ? '≈' : ''}${_value(after)}', p.accent),
          ],
        ),
      ),
    );
  }
}
