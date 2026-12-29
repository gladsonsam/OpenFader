import 'package:material_ui/material_ui.dart';

import '../core/console_controls.dart';
import '../ui/console.dart';

/// Browse only the controls and values reported by the connected provider.
class ConsoleControlsPage extends StatefulWidget {
  const ConsoleControlsPage({super.key, required this.store});
  final ConsoleControlsStore store;

  @override
  State<ConsoleControlsPage> createState() => _ConsoleControlsPageState();
}

class _ConsoleControlsPageState extends State<ConsoleControlsPage> {
  @override
  void initState() {
    super.initState();
    widget.store.open('/');
  }

  bool _sent(ConsoleControlItem item) =>
      widget.store.sent.containsKey(item.path);

  /// As it was chosen, while the mixer has not answered.
  Object? _shown(ConsoleControlItem item) =>
      _sent(item) ? widget.store.sent[item.path] : item.value;

  String _value(ConsoleControlItem item) {
    final value = _shown(item);
    if (!item.valueKnown || value == null) return '–';
    if (item.kind == ConsoleControlKind.bitset && value is int) {
      final labels = item.choices
          .where(
            (choice) =>
                choice.value is int && (value & (choice.value as int)) != 0,
          )
          .map((choice) => choice.label)
          .join(', ');
      return labels.isNotEmpty
          ? labels
          : value == 0
          ? 'None'
          : 'Other selection';
    }
    if (item.kind == ConsoleControlKind.enumeration) {
      for (final choice in item.choices) {
        if (choice.value == value) return choice.label;
      }
      return '–';
    }
    if (value is bool) return value ? 'On' : 'Off';
    var display = '$value';
    if (value is num && value.isFinite) {
      display = value == value.roundToDouble()
          ? value.toStringAsFixed(0)
          : value.toStringAsPrecision(5);
      if (display.contains('.') && !display.contains('e')) {
        display = display
            .replaceFirst(RegExp(r'0+$'), '')
            .replaceFirst(RegExp(r'\.$'), '');
      }
    }
    return '$display${item.unit == null || item.unit!.isEmpty ? '' : ' ${item.unit}'}';
  }

  String? _reason(ConsoleControlItem item) {
    if (item.unavailableReason != null) return item.unavailableReason;
    if (item.readOnly) return 'Read only';
    if (item.revision == null) return 'Wait until the mixer has been read';
    if (item.kind == ConsoleControlKind.action) {
      return item.choices.isEmpty ? 'Action unavailable' : null;
    }
    if (!item.valueKnown || item.value == null) return 'Wait until the mixer has been read';
    if ((item.kind == ConsoleControlKind.boolean && item.value is! bool) ||
        (item.kind == ConsoleControlKind.text && item.value is! String) ||
        ((item.kind == ConsoleControlKind.integer ||
                item.kind == ConsoleControlKind.number) &&
            (item.value is! num || !(item.value! as num).isFinite))) {
      return 'Current value unavailable';
    }
    if (item.kind == ConsoleControlKind.bitset &&
        (item.value is! int ||
            item.choices.isEmpty ||
            item.choices.any(
              (choice) => choice.value is! int || (choice.value as int) <= 0,
            ))) {
      return 'Choices unavailable';
    }
    if (item.kind == ConsoleControlKind.enumeration &&
        (!item.choices.any((choice) => choice.value == item.value) ||
            item.choices.isEmpty)) {
      return 'Value or choices unavailable';
    }
    if ((item.kind == ConsoleControlKind.number ||
            item.kind == ConsoleControlKind.integer) &&
        (item.min == null ||
            item.max == null ||
            !item.min!.isFinite ||
            !item.max!.isFinite ||
            item.min! > item.max!)) {
      return 'Control range unavailable';
    }
    return null;
  }

  /// What the mixer names but cannot do from here. It has no state to wait
  /// for.
  static bool _missing(ConsoleControlItem item) =>
      (item.kind == ConsoleControlKind.branch ||
          item.kind == ConsoleControlKind.action) &&
      item.unavailableReason != null &&
      item.revision == null &&
      !item.valueKnown &&
      item.choices.isEmpty;

  Future<void> _edit(BuildContext anchor, ConsoleControlItem item) async {
    if (_reason(item) != null || _sent(item)) return;
    Object? next;
    var selectedNullAction = false;
    if (item.kind == ConsoleControlKind.bitset) {
      var draft = item.value! as int;
      next = await showConsoleDialog<int>(
        context,
        builder: (context) => StatefulBuilder(
          builder: (context, setState) => ConsoleDialog(
            title: item.label,
            content: ConsoleSections(
              children: [
                for (final choice in item.choices)
                  ConsoleCheckRow(
                    label: choice.label,
                    checked: (draft & (choice.value as int)) != 0,
                    onTap: () => setState(() => draft ^= choice.value as int),
                  ),
              ],
            ),
            actions: consoleDialogActions(
              context,
              confirmLabel: 'Apply',
              onConfirm: () => Navigator.pop(context, draft),
            ),
          ),
        ),
      );
    } else if (item.kind == ConsoleControlKind.action &&
        item.choices.length == 1) {
      next = item.choices.single.value;
      selectedNullAction = next == null;
    } else if (item.kind == ConsoleControlKind.boolean && item.value is bool) {
      next = !(item.value! as bool);
    } else if (item.kind == ConsoleControlKind.enumeration ||
        item.kind == ConsoleControlKind.action) {
      final selected = await showAnchoredMenu<ConsoleControlChoice>(anchor, [
        for (final choice in item.choices)
          CheckedPopupMenuItem(
            value: choice,
            checked:
                item.kind != ConsoleControlKind.action &&
                choice.value == item.value,
            child: Text(choice.label),
          ),
      ]);
      if (selected == null) return;
      next = selected.value;
      selectedNullAction =
          item.kind == ConsoleControlKind.action && next == null;
    } else if (item.kind == ConsoleControlKind.text ||
        item.kind == ConsoleControlKind.integer ||
        item.kind == ConsoleControlKind.number) {
      final draft = await showConsoleNameDialog(
        context,
        title: item.label,
        confirmLabel: 'Apply',
        initialValue: '${item.value}',
        fieldLabel: item.kind == ConsoleControlKind.text
            ? item.unit
            : '${item.min}–${item.max}${item.unit == null || item.unit!.isEmpty ? '' : ' ${item.unit}'}',
      );
      if (draft == null) return;
      if (item.kind == ConsoleControlKind.text) {
        next = draft;
      } else {
        final typed = draft.trim().replaceAll(',', '.').replaceAll('−', '-');
        final parsed = item.kind == ConsoleControlKind.integer
            ? int.tryParse(typed)
            : double.tryParse(typed);
        if (parsed == null ||
            !parsed.isFinite ||
            parsed < item.min! ||
            parsed > item.max!) {
          if (mounted) {
            showConsoleFeedback(
              context,
              'Enter a value from ${item.min} to ${item.max}.',
            );
          }
          return;
        }
        final step = item.step;
        if (step != null && step.isFinite && step > 0) {
          final offset = (parsed - item.min!) / step;
          if ((offset - offset.round()).abs() > 0.0001) {
            if (mounted) {
              showConsoleFeedback(context, 'Use steps of $step.');
            }
            return;
          }
        }
        next = parsed;
      }
    }
    if ((next == null && !selectedNullAction) ||
        (item.kind != ConsoleControlKind.action && next == item.value)) {
      return;
    }
    final result = await widget.store.write(item, next);
    if (mounted && result != null) {
      showConsoleFeedback(context, result);
    }
  }

  /// What each store has told already, so that opening the page again does not
  /// repeat it.
  static final _told = Expando<String>();
  String? _telling;

  String? _news(String? reason) {
    if (reason != null && _told[widget.store] != reason) {
      _told[widget.store] = _telling = reason;
    }
    return reason == _telling ? reason : null;
  }

  static final _groups = <(String, bool Function(ConsoleControlKind))>[
    ('Pages', (kind) => kind == ConsoleControlKind.branch),
    ('Actions', (kind) => kind == ConsoleControlKind.action),
    (
      'Values',
      (kind) =>
          kind != ConsoleControlKind.branch &&
          kind != ConsoleControlKind.action,
    ),
  ];

  /// One surface with as many columns as leave room for a name and its value.
  /// Rows are built as they come into view, for there can be hundreds.
  Widget _group(
    String title,
    List<ConsoleControlItem> items,
    double width, {
    Widget? end,
  }) {
    final keys =
        items.first.kind == ConsoleControlKind.branch ||
        items.first.kind == ConsoleControlKind.action;
    final columns = (width / (AppDesign.touchTarget * (keys ? 5 : 8)))
        .floor()
        .clamp(1, keys ? 4 : 3);
    return SliverPadding(
      padding: AppDesign.panelPadding.copyWith(bottom: 0),
      sliver: ConsoleGroupSliver(
        title: title,
        end: end,
        sliver: SliverList.separated(
          itemCount: (items.length / columns).ceil(),
          separatorBuilder: (_, _) => const SizedBox(height: AppDesign.spaceSm),
          itemBuilder: (context, row) => Row(
            spacing: keys ? AppDesign.spaceSm : AppDesign.spaceXl,
            children: [
              for (var i = row * columns; i < (row + 1) * columns; i++)
                Expanded(
                  child: i < items.length
                      ? _item(items[i])
                      : const SizedBox.shrink(),
                ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _item(ConsoleControlItem item) => Builder(
    key: ValueKey(item.path),
    builder: (context) {
      final branch = item.kind == ConsoleControlKind.branch;
      if (branch || item.kind == ConsoleControlKind.action) {
        final reason = branch ? item.unavailableReason : _reason(item);
        return ConsoleKey(
          label: item.label,
          // The name at the left, what a tap does at the right.
          width: double.infinity,
          trailing: Icon(
            branch
                ? Icons.chevron_right
                : item.choices.length > 1
                ? Icons.arrow_drop_down
                : Icons.play_arrow,
            size: AppDesign.iconSize,
          ),
          unavailableReason: reason,
          onPressed: reason != null
              ? null
              : branch
              ? () => widget.store.open(item.path)
              : () => _edit(context, item),
        );
      }
      if (_reason(item) != null) {
        return ConsoleReadoutRow(label: item.label, value: _value(item));
      }
      if (item.kind == ConsoleControlKind.boolean) {
        return ConsoleSwitchRow(
          label: item.label,
          value: _shown(item) == true,
          onChanged: (_) => _edit(context, item),
        );
      }
      return Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: ConsoleText(
              item.label,
              tone: ConsoleTextTone.muted,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          Expanded(
            child: Builder(
              builder: (anchor) => ConsoleKey(
                label: _value(item),
                semanticLabel: '${item.label}, ${_value(item)}',
                expand: true,
                horizontalPadding: AppDesign.spaceSm,
                onPressed: () => _edit(anchor, item),
              ),
            ),
          ),
        ],
      );
    },
  );

  Widget _actionKey(BuildContext anchor, ConsoleControlItem item) {
    final reason = _reason(item);
    return ConsoleKey(
      label: item.label,
      trailing: Icon(
        item.choices.length > 1 ? Icons.arrow_drop_down : Icons.play_arrow,
        size: AppDesign.iconSize,
      ),
      unavailableReason: reason,
      onPressed: reason != null ? null : () => _edit(anchor, item),
    );
  }

  Widget _listGroup(
    String title,
    List<ConsoleControlItem> items, {
    Widget? end,
  }) => SliverPadding(
    padding: AppDesign.panelPadding.copyWith(bottom: 0),
    sliver: ConsoleGroupSliver(
      title: title,
      end: end,
      sliver: SliverList.separated(
        itemCount: items.length,
        separatorBuilder: (_, _) => const SizedBox(height: AppDesign.spaceSm),
        itemBuilder: (context, index) => KeyedSubtree(
          key: ValueKey(items[index].path),
          child: _item(items[index]),
        ),
      ),
    ),
  );

  Widget _transportGroup(List<ConsoleControlItem> items, {Widget? end}) =>
      SliverPadding(
        padding: AppDesign.panelPadding.copyWith(bottom: 0),
        sliver: ConsoleGroupSliver(
          title: 'Transport',
          end: end,
          sliver: SliverToBoxAdapter(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                spacing: AppDesign.spaceSm,
                children: [
                  for (final item in items)
                    Builder(
                      key: ValueKey(item.path),
                      builder: (anchor) => _actionKey(anchor, item),
                    ),
                ],
              ),
            ),
          ),
        ),
      );

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.store,
      builder: (context, _) {
        final palette = ConsolePalette.of(context);
        final store = widget.store;
        final items = [
          for (final item in store.items)
            if (!_missing(item)) item,
        ];
        final status = ConsoleStatusLine(
          store.receipt ?? store.unavailableReason,
          tone: ConsoleTextTone.muted,
          padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        );
        // The first page has no way back.
        final first = store.breadcrumbs.length < 2;
        final refresh = ConsoleIconButton(
          label: 'Refresh controls',
          filled: true,
          onPressed: store.loading ? null : store.refresh,
          child: const Icon(Icons.refresh),
        );
        final groups = [
          for (final (title, kinds) in _groups)
            if ([
                  for (final item in items)
                    if (kinds(item.kind)) item,
                ]
                case final shown when shown.isNotEmpty)
              (title, shown),
        ];
        return ColoredBox(
          color: palette.page,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (!first)
                Padding(
                  padding: AppDesign.panelPadding.copyWith(
                    bottom: AppDesign.spaceXs,
                  ),
                  child: Wrap(
                    spacing: AppDesign.spaceXs,
                    children: [
                      for (final crumb in store.breadcrumbs)
                        ConsoleButton(
                          variant: ConsoleButtonVariant.quiet,
                          onPressed: () => store.open(crumb.path),
                          label: crumb.label,
                        ),
                    ],
                  ),
                ),
              ConsoleBusyBar(busy: store.loading),
              // The first page has no line for them, so the list never moves.
              if (first)
                ConsoleFeedback(
                  message:
                      store.receipt ??
                      (items.isEmpty ? null : _news(store.unavailableReason)),
                )
              else
                status,
              Expanded(
                child: items.isEmpty && !store.loading
                    ? Center(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          spacing: AppDesign.spaceMd,
                          children: [
                            // Otherwise the line above says why.
                            if (first || store.unavailableReason == null)
                              Text(
                                store.unavailableReason ??
                                    'No controls are available here.',
                                textAlign: TextAlign.center,
                                style: AppDesign.type(
                                  AppDesign.body,
                                  color: palette.mutedText,
                                ),
                              ),
                            refresh,
                          ],
                        ),
                      )
                    : LayoutBuilder(
                        builder: (context, box) {
                          final pages = [
                            for (final item in items)
                              if (item.kind == ConsoleControlKind.branch) item,
                          ];
                          final actions = [
                            for (final item in items)
                              if (item.kind == ConsoleControlKind.action) item,
                          ];
                          final leading = <ConsoleControlItem>[];
                          final trailing = <ConsoleControlItem>[];
                          var beforeActions = true;
                          for (final item in items) {
                            if (item.kind == ConsoleControlKind.action) {
                              beforeActions = false;
                            } else if (item.kind != ConsoleControlKind.branch) {
                              (beforeActions ? leading : trailing).add(item);
                            }
                          }
                          final slivers = switch (store.layout) {
                            ConsoleControlLayout.recorder => [
                              if (leading.isNotEmpty)
                                _listGroup('Status', leading, end: refresh),
                              if (actions.isNotEmpty)
                                _transportGroup(
                                  actions,
                                  end: leading.isEmpty ? refresh : null,
                                ),
                              if (trailing.isNotEmpty)
                                _listGroup(
                                  'Values',
                                  trailing,
                                  end: leading.isEmpty && actions.isEmpty
                                      ? refresh
                                      : null,
                                ),
                              if (pages.isNotEmpty)
                                _group(
                                  'Pages',
                                  pages,
                                  box.maxWidth,
                                  end: leading.isEmpty &&
                                          actions.isEmpty &&
                                          trailing.isEmpty
                                      ? refresh
                                      : null,
                                ),
                            ],
                            ConsoleControlLayout.list => [
                              _listGroup('Entries', items, end: refresh),
                            ],
                            ConsoleControlLayout.standard => [
                              for (final (index, (title, shown))
                                  in groups.indexed)
                                _group(
                                  title,
                                  shown,
                                  box.maxWidth,
                                  end: index == 0 ? refresh : null,
                                ),
                            ],
                          };
                          return CustomScrollView(
                            slivers: [
                              ...slivers,
                              const SliverToBoxAdapter(
                                child: SizedBox(height: AppDesign.spaceMd),
                              ),
                            ],
                          );
                        },
                      ),
              ),
            ],
          ),
        );
      },
    );
  }
}
