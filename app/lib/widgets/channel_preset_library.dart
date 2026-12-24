import 'package:material_ui/material_ui.dart';

import '../core/channel_clipboard.dart';
import '../core/channel_preset_store.dart';
import '../ui/console.dart';

/// Lives inside the channel popover. The parent owns navigation and the
/// captured strip. No second channel picker can replace the destination.
class ChannelPresetPanel extends StatefulWidget {
  final ChannelPresetStore store;
  final ChannelProcessingTarget target;
  final ValueChanged<bool> onApplying;

  const ChannelPresetPanel({
    super.key,
    required this.store,
    required this.target,
    required this.onApplying,
  });

  @override
  State<ChannelPresetPanel> createState() => ChannelPresetPanelState();
}

enum _Page { library, save, rename, delete, recall, review }

class ChannelPresetPanelState extends State<ChannelPresetPanel> {
  final _name = TextEditingController();
  final _chosen = <ChannelSegment>{};
  ChannelPresetMenu? _menu;
  List<SavedChannelPreset> _items = const [];
  String? _others;
  SavedChannelPreset? _item;
  SavedChannelPreset? _managing;
  ChannelProcessingPaste? _review;

  /// Shown while it is being applied.
  ChannelProcessingPaste? _sent;
  var _page = _Page.library;
  bool _busy = true, _applying = false, _stopping = false;
  String? _error, _message;

  ChannelPresetStore get _store => widget.store;

  @override
  void initState() {
    super.initState();
    _run(() async {
      final store = _store;
      final menu = await store.openChannelPresets(widget.target);
      if (!mounted) {
        store.closeChannelPresets(menu);
        return;
      }
      _menu = menu;
      await _reload();
    });
  }

  @override
  void dispose() {
    final menu = _menu;
    if (menu != null) {
      _store.closeChannelPresets(menu);
    } else if (_busy) {
      _store.cancelChannelProcessing();
    }
    _name.dispose();
    super.dispose();
  }

  Future<void> _run(Future<void> Function() operation) async {
    setState(() {
      _error = _message = null;
      _busy = true;
    });
    try {
      await operation();
    } catch (error) {
      if (mounted) {
        _error = error is StateError ? error.message : 'Preset unavailable.';
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _reload() async {
    final items = await _store.channelPresets(_menu!);
    if (!mounted) return;
    _items = items.fit;
    _others = items.others;
    _managing = null;
    _page = _Page.library;
    _item = null;
  }

  void _open(_Page page, [SavedChannelPreset? item]) {
    if (_busy) return;
    setState(() {
      final label = item?.name ?? '';
      _name.value = TextEditingValue(
        text: label,
        selection: TextSelection(baseOffset: 0, extentOffset: label.length),
      );
      _managing = null;
      _item = item;
      _chosen
        ..clear()
        ..addAll(item?.segments ?? _menu!.segments);
      _error = _message = null;
      _page = page;
    });
  }

  /// Returns true if this panel consumed the popover's back action.
  bool back() {
    if (_busy) return _applying;
    if (_managing != null) {
      setState(() => _managing = null);
      return true;
    }
    if (_page == _Page.library) return false;
    if (_page == _Page.review) {
      _store.cancelChannelProcessing();
      setState(() {
        _review = null;
        _page = _Page.recall;
        _message = _error = null;
      });
    } else {
      dropFieldFocus(context);
      _open(_Page.library);
    }
    return true;
  }

  void _save() {
    if (_busy) return;
    final text = _name.text.trim();
    final error = validateChannelPresetName(text);
    if (error != null) {
      setState(() => _error = error);
      return;
    }
    dropFieldFocus(context);
    _run(() async {
      final item = _item;
      if (item == null) {
        await _store.saveChannelPreset(_menu!, text, _chosen);
      } else {
        await _store.renameChannelPreset(_menu!, item, text);
      }
      if (mounted) await _reload();
    });
  }

  void _delete() {
    if (_busy) return;
    _run(() async {
      await _store.deleteChannelPreset(_menu!, _item!);
      if (mounted) await _reload();
    });
  }

  void _preview() {
    if (_busy) return;
    _run(() async {
      // A refresh replaces the old proposal even if nothing differs anymore.
      _review = null;
      _page = _Page.recall;
      final review = await _store.prepareChannelPreset(_menu!, _item!, _chosen);
      if (!mounted) return;
      if (review.settings == 0) {
        _store.cancelChannelProcessing();
        _message = review.status;
      } else {
        _page = _Page.review;
        _review = review;
      }
    });
  }

  void _apply() {
    if (_busy || _review == null) return;
    final review = _review!;
    _sent = review;
    _review = null;
    _applying = true;
    _stopping = false;
    widget.onApplying(true);
    _run(() async {
      try {
        final result = await _store.pasteChannelProcessing(review);
        if (!mounted) return;
        _error = result.error;
        if (result.ok) _message = review.status;
      } finally {
        if (mounted) {
          _page = _Page.library;
          _item = null;
          _applying = false;
          widget.onApplying(false);
        }
      }
    });
  }

  Widget _sectionPicker() {
    final sections = _item?.segments ?? _menu!.segments;
    Widget button(ChannelSegment section, double width) {
      final selected = _chosen.contains(section);
      return SizedBox(
        width: width,
        child: MergeSemantics(
          child: ConsoleButton(
            label: section.label,
            selected: selected,
            padding: ConsoleButtonPadding.tight,
            onPressed: () => setState(() {
              _error = _message = null;
              selected ? _chosen.remove(section) : _chosen.add(section);
            }),
          ),
        ),
      );
    }

    return Padding(
      padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
      child: LayoutBuilder(
        builder: (context, box) {
          const gap = AppDesign.spaceSm;
          final min = MediaQuery.textScalerOf(context).scale(52) + 12;
          final count = sections.length;
          final cols = box.maxWidth >= count * (min + gap) - gap
              ? count
              : box.maxWidth >= min * 2 + gap
              ? 2
              : 1;
          final width = (box.maxWidth - (cols - 1) * gap) / cols;
          return Wrap(
            spacing: gap,
            runSpacing: gap,
            children: [for (final s in sections) button(s, width)],
          );
        },
      ),
    );
  }

  Widget _row(
    IconData icon,
    String label, {
    String? about,
    double? height,
    bool section = true,
    required VoidCallback? onPressed,
  }) => ConsoleKey(
    section: section,
    width: double.infinity,
    height: height,
    label: label,
    semanticLabel: about == null ? null : '$label, $about',
    onPressed: onPressed,
    glyph: Row(
      spacing: AppDesign.spaceMd,
      children: [
        Icon(icon, size: AppDesign.iconSize),
        Expanded(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              ConsoleShrink(
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (about != null)
                ConsoleText(
                  about,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
            ],
          ),
        ),
      ],
    ),
  );

  Widget _libraryEntry(SavedChannelPreset item) {
    final height = ConsoleSectionRow.twoLinesOf(context);
    final open = _managing == item;
    Widget key(String label, IconData icon, VoidCallback onPressed) =>
        ConsoleIconKey(
          label: label,
          icon: icon,
          height: height,
          onPressed: _busy ? null : onPressed,
        );
    return ConsoleSectionRow(
      height: height,
      children: [
        Expanded(
          child: _row(
            Icons.bookmark_outline,
            item.name,
            about: item.segments.map((s) => s.label).join(' · '),
            height: height,
            onPressed: () => _open(_Page.recall, item),
          ),
        ),
        if (open) ...[
          key('Rename', Icons.edit_outlined, () => _open(_Page.rename, item)),
          key('Delete', Icons.delete_outline, () => _open(_Page.delete, item)),
        ],
        key(
          open ? 'Hide actions' : 'Manage ${item.name}',
          open ? Icons.close : Icons.more_horiz,
          () => setState(() => _managing = open ? null : item),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final menu = _menu;
    final valid = menu != null && _store.channelPresetsCurrent(menu);
    final feedback = _error ?? _message;
    final others = valid && _page == _Page.library && _items.isEmpty
        ? _others
        : null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        ConsoleBusyBar(busy: _busy),
        ConsoleStatusLine(
          _busy
              ? null
              : feedback ??
                    (valid ? others : 'Channel changed. Reopen presets.'),
          tone: _error != null || !valid
              ? ConsoleTextTone.danger
              : feedback == null
              ? ConsoleTextTone.muted
              : ConsoleTextTone.accent,
          padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceXs),
        ),
        if (_applying) ...[
          ChannelPasteReview(_sent!),
          const SizedBox(height: AppDesign.spaceMd),
          ConsoleButton(
            label: _stopping ? 'Stopping…' : 'Stop',
            icon: Icons.stop,
            onPressed: _stopping
                ? null
                : () {
                    setState(() => _stopping = true);
                    _store.cancelChannelProcessing();
                  },
          ),
        ] else if (valid) ...[
          if (_page == _Page.library) ...[
            _row(
              Icons.add,
              'Save current',
              section: false,
              height: AppDesign.controlHeight,
              onPressed: () => _open(_Page.save),
            ),
            if (_items.isNotEmpty) ...[
              const SizedBox(height: AppDesign.spaceMd),
              const ConsolePopoverTitle('Saved'),
              ConsoleSections(
                children: [for (final item in _items) _libraryEntry(item)],
              ),
            ],
          ] else if (_page == _Page.rename || _page == _Page.save) ...[
            TextField(
              controller: _name,
              autofocus: true,
              autocorrect: false,
              textCapitalization: TextCapitalization.sentences,
              decoration: const InputDecoration(labelText: 'Preset name'),
              maxLength: kChannelPresetMaxNameLength,
              onChanged: (_) => setState(() => _error = null),
              onSubmitted: _chosen.isEmpty ? null : (_) => _save(),
            ),
            if (_page == _Page.save) _sectionPicker(),
            ConsoleButton(
              label: _page == _Page.save ? 'Save' : 'Rename',
              variant: ConsoleButtonVariant.primary,
              onPressed: _chosen.isEmpty || _name.text.trim().isEmpty
                  ? null
                  : _save,
            ),
          ] else if (_page == _Page.delete) ...[
            Text('Delete “${_item!.name}” from this device?'),
            const SizedBox(height: AppDesign.spaceMd),
            ConsoleButton(
              label: 'Delete',
              variant: ConsoleButtonVariant.destructive,
              onPressed: _delete,
            ),
          ] else if (_page == _Page.recall) ...[
            Text(_item!.name),
            _sectionPicker(),
            ConsoleButton(
              label: 'Review',
              variant: ConsoleButtonVariant.primary,
              onPressed: _chosen.isEmpty ? null : _preview,
            ),
          ] else if (_page == _Page.review) ...[
            if (_store.channelPresetReviewCurrent(_review!)) ...[
              ChannelPasteReview(_review!),
              const SizedBox(height: AppDesign.spaceMd),
              ConsoleButton(
                label: 'Apply',
                variant: ConsoleButtonVariant.primary,
                onPressed: _apply,
              ),
            ] else ...[
              const Text('Processing changed'),
              const SizedBox(height: AppDesign.spaceMd),
              ConsoleButton(
                label: 'Review again',
                variant: ConsoleButtonVariant.secondary,
                onPressed: _preview,
                icon: Icons.refresh,
              ),
            ],
          ],
        ],
      ],
    );
  }
}

/// A sidechain key can move on one input while other changes affect both.
class ChannelPasteReview extends StatelessWidget {
  const ChannelPasteReview(this.proposal, {super.key});
  final ChannelProcessingPaste proposal;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final hint = AppDesign.type(AppDesign.smallLabel, color: p.mutedText);
    final value = AppDesign.type(AppDesign.body, color: p.text);
    final changed = AppDesign.type(
      AppDesign.body,
      color: p.accent,
      weight: FontWeight.w600,
    );
    Widget row(ProcessingChange change) {
      final label = change.label;
      final before = change.before;
      final after = change.after;
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceXs),
        child: Wrap(
          spacing: AppDesign.spaceSm,
          runSpacing: AppDesign.spaceXs,
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(
              label.isEmpty
                  ? 'Setting'
                  : '${label[0].toUpperCase()}${label.substring(1)}',
              style: value,
            ),
            if (before != null && after != null)
              Text.rich(
                TextSpan(
                  style: value,
                  children: [
                    TextSpan(
                      text: before,
                      style: TextStyle(color: p.mutedText),
                    ),
                    const TextSpan(text: ' → '),
                    TextSpan(text: after, style: changed),
                  ],
                ),
              ),
          ],
        ),
      );
    }

    Widget changes(ProcessingChanges group) {
      final title = Row(
        children: [
          Icon(
            group.shared ? Icons.link : Icons.tune,
            size: AppDesign.removeIconSize,
            color: p.accent,
          ),
          const SizedBox(width: AppDesign.spaceSm),
          Expanded(child: Text(group.target, style: changed)),
          if (group.rows.length > 1)
            Text('${group.rows.length} changes', style: hint),
        ],
      );
      final rows = [for (final change in group.rows) row(change)];
      if (group.rows.length > 3) {
        return ExpansionTile(
          shape: const Border(),
          collapsedShape: const Border(),
          tilePadding: EdgeInsets.zero,
          minTileHeight: AppDesign.touchTarget,
          title: title,
          expandedCrossAxisAlignment: CrossAxisAlignment.stretch,
          children: rows,
        );
      }
      final repeat =
          !group.shared &&
          proposal.groups.length == 1 &&
          (proposal.destination == group.target ||
              proposal.destination.startsWith('${group.target} · '));
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (!repeat) ...[title, const SizedBox(height: AppDesign.spaceXs)],
          ...rows,
        ],
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (proposal.source != proposal.destination) ...[
          Text(proposal.source, style: hint),
          const SizedBox(height: AppDesign.spaceXs),
        ],
        Text(
          proposal.source == proposal.destination
              ? proposal.destination
              : '→ ${proposal.destination}',
          style: AppDesign.type(
            AppDesign.controlLabel,
            color: p.text,
            weight: FontWeight.w600,
          ),
        ),
        for (final group in proposal.groups)
          Container(
            margin: const EdgeInsets.only(top: AppDesign.spaceMd),
            padding: AppDesign.controlPadding,
            decoration: BoxDecoration(
              color: p.well,
              borderRadius: AppDesign.radius,
            ),
            child: changes(group),
          ),
        if (proposal.inactive ||
            proposal.leftOut.isNotEmpty ||
            proposal.settings > 1) ...[
          const SizedBox(height: AppDesign.spaceMd),
          if (proposal.leftOut.isNotEmpty)
            Text(
              '${proposal.leftOut.join(', ')} left out. '
              'Only standard models can be copied.',
              style: hint,
            ),
          if (proposal.inactive)
            Text('Inactive settings unchanged', style: hint),
          if (proposal.settings > 1)
            Text('Stopping keeps completed changes.', style: hint),
        ],
      ],
    );
  }
}
