part of '../settings.dart';

/// Where Settings was left: the page, and how far each one was scrolled.
class SettingsPlace {
  SettingsSection? _page;
  SettingsSection _section = SettingsSection.mixer;
  final _scrolls = PageStorageBucket();

  /// Settings shows [section] next.
  void open(SettingsSection section) => _page = _section = section;

  bool isAt(SettingsSection section) => _section == section;

  SettingsSection get section => _section;
}

/// A setting that search finds. [row] is the name of its row or key, or of its
/// page. [words] are other names for it.
/// A [link] leads out of Settings.
typedef _Found = ({
  SettingsSection section,
  String row,
  String words,

  /// The mixer has it, not this device.
  bool ofMixer,
  SettingsLink? link,
});

/// Keep the names here the same as on the pages.
const _settingsRows = <(SettingsSection, List<(String, String)>)>[
  (
    SettingsSection.connections,
    [('Connections', 'mixer network find discover address add wifi')],
  ),
  (
    SettingsSection.sharing,
    [
      ('OpenFader apps', 'server connect remote phone tablet port'),
      ('Web browsers', 'browser web access address ipad iphone'),
      ('Password', 'sign in secure'),
      ('Add device', 'join code qr share'),
      ('New devices', 'view only full access'),
    ],
  ),
  (
    SettingsSection.mixer,
    [
      ('Name', 'rename mixer'),
      ('Network settings', 'lan ip address'),
    ],
  ),
  (
    SettingsSection.access,
    [('Access limits', 'lock passcode restrict password children')],
  ),
  (
    SettingsSection.layout,
    [
      ('Edit mixer', 'layout strips pages bars buttons meters customize'),
      ('New layout', 'setup name person venue'),
      ('Front of house', 'starting layouts template reset default'),
      ('Save to a file', 'layout export'),
      ('Open a file', 'layout import load'),
      ('Share', 'layout send'),
      ('Go back to previous layout', 'undo restore'),
      ('Earlier layouts', 'backup history restore'),
    ],
  ),
  (
    SettingsSection.look,
    [
      ('Appearance', 'dark light theme mode night'),
      ('High contrast', 'black white readable sunlight'),
      ('Accent color', 'theme colour'),
      ('Interface size', 'text zoom scale larger smaller'),
      ('Keep screen awake', 'sleep display'),
      ('Hold clip indicators', 'meter red'),
      (
        'Live help',
        'hints assistant feedback clipping muted microphone service warning',
      ),
      ('Refresh rate', 'meter speed battery'),
      ('Peak hold', 'meter'),
      ('Larger fader touch targets', 'big buttons size'),
      ('Select on fader touch', 'channel'),
      ('Follow last solo', 'pfl'),
      ('Same channel on devices', 'follow select sync'),
      ('Exclusive solo', 'pfl one'),
      ('Tap', 'touching a channel name gesture rename mute solo'),
      ('Double tap', 'touching a channel name gesture'),
      ('Hold', 'touching a channel name gesture'),
      ('Start on', 'open startup screen'),
      ('Find mixers automatically', 'discover search network'),
      ('Reconnect to the last mixer', 'automatic connect'),
      ('Close to tray', 'desktop window'),
      ('Start in tray at sign-in', 'desktop login startup'),
    ],
  ),
  (
    SettingsSection.files,
    [
      ('Export backup', 'save file copy shows scenes layouts presets mixes'),
      ('Import backup', 'restore add file open'),
      ('Back up automatically', 'backup mixes'),
      ('Import mix', 'local mixes add file open'),
      ('Open offline mixer', 'work'),
      ('Clear cache', 'app storage size free space'),
      ('Forget saved mixers', 'delete recent address'),
      ('Reset preferences', 'default settings'),
      ('Delete layouts', 'reset remove'),
      ('Delete local mixes', 'remove'),
      ('Reset all app data', 'erase factory'),
    ],
  ),
  (
    SettingsSection.help,
    [
      ('Report a bug', 'support problem issue'),
      ('Request a feature', 'support idea'),
      ('Export diagnostics', 'log support'),
      ('Check now', 'app update upgrade release'),
      ('Update automatically', 'app upgrade download'),
      ('What is new', 'update release notes changelog'),
      ('Version', 'app release number'),
      ('Source code', 'project'),
      ('Contributors', 'project'),
      ('Licences & credits', 'license project'),
    ],
  ),
  (
    SettingsSection.connectionHelp,
    [('Connection help', 'reconnect appear problem')],
  ),
  (SettingsSection.keyboard, [('Keyboard', 'keys shortcuts')]),
];

/// What the mixer itself can set, and other names for it.
List<(String, String)> _mixerRows(SettingsStore store) => [
  for (final MapEntry(key: title, value: group)
      in _setupGroups(store).entries) ...[
    for (final control in group.controls)
      (
        _MixerDetail._short(control, title),
        '$title ${control.label} ${control.targetLabel}',
      ),
    for (final action in group.actions) (action.label, title),
  ],
];

/// Settings with every word of [query] in them. Names come before other words.
List<_Found> _findSettings(
  String query,
  SettingsStore store,
  bool desktop,
  List<SettingsLink> links,
) {
  final words = query.toLowerCase().split(' ').where((w) => w.isNotEmpty);
  if (words.isEmpty) return const [];
  const ofUpdates = {'Check now', 'Update automatically', 'What is new'};
  const onDesktop = {'Close to tray', 'Start in tray at sign-in'};
  // Without files of its own a browser has none of these.
  const withFiles = {
    'Export backup',
    'Import backup',
    'Back up automatically',
    'Import mix',
    'Open offline mixer',
    'Clear cache',
    'Delete local mixes',
    'Export diagnostics',
  };
  const ofLayout = {
    'Save to a file',
    'New layout',
    'Front of house',
    'Share',
    'Open a file',
    'Earlier layouts',
  };
  final files = store.mixes.unavailableReason == null;
  final layout = store.layouts.unavailable == null;
  _Found own(
    SettingsSection section,
    String row, {
    String words = '',
    bool ofMixer = false,
  }) => (
    section: section,
    row: row,
    words: words,
    ofMixer: ofMixer,
    link: null,
  );
  final all = <_Found>[
    for (final link in links)
      (
        section: SettingsSection.help,
        row: link.label,
        words: '${link.words} ${link.place ?? ''}',
        ofMixer: false,
        link: link,
      ),
    for (final (section, rows) in _settingsRows) ...[
      if (!rows.any((row) => row.$1 == section.label))
        own(section, section.label),
      for (final (row, words) in rows)
        if ((desktop || !onDesktop.contains(row)) &&
            (store.updates != null || !ofUpdates.contains(row)) &&
            (files || !withFiles.contains(row)) &&
            (layout || !ofLayout.contains(row)) &&
            (row != 'Share' || store.layouts.canShare) &&
            (row != 'Go back to previous layout' ||
                store.layouts.hasPrevious) &&
            (row != 'Earlier layouts' || store.layouts.backups.isNotEmpty) &&
            (row != 'Network settings' || store.storedLan.lanOffered) &&
            (row != 'Forget saved mixers' ||
                store.recents.items.isNotEmpty) &&
            (row != 'Live help' || store.liveHelpOffered) &&
            (row != 'Exclusive solo' || store.exclusiveSoloScope != null))
          own(
            section,
            row,
            words: words,
            ofMixer: section == SettingsSection.mixer,
          ),
      // What this mixer itself can set.
      if (section == SettingsSection.mixer && store.mixerConnected)
        for (final (row, words) in _mixerRows(store))
          own(section, row, words: words, ofMixer: true),
    ],
  ];
  bool named(_Found found) =>
      words.every((word) => found.row.toLowerCase().contains(word));
  return [
    ...all.where(named),
    for (final found in all)
      if (!named(found) &&
          words.every(
            (word) =>
                '${found.row} ${found.words} '
                        '${found.link == null ? _pathOf(found) : ''}'
                    .toLowerCase()
                    .contains(word),
          ))
        found,
  ];
}

/// Where [found] is, under its name in the results.
String _pathOf(_Found found) => [
  found.section.parent?.label,
  found.section.label,
].nonNulls.where((name) => name != found.row).join(', ');

class _SettingsSearchField extends StatelessWidget {
  final TextEditingController query;
  final VoidCallback onOpen;
  const _SettingsSearchField({required this.query, required this.onOpen});

  @override
  Widget build(BuildContext context) => TextField(
    controller: query,
    textInputAction: TextInputAction.search,
    onSubmitted: (_) => onOpen(),
    decoration: InputDecoration(
      hintText: 'Search settings',
      prefixIcon: const ConsoleSearchIcon(),
      suffixIcon: query.text.isEmpty
          ? null
          : ConsoleIconButton(
              label: 'Clear search',
              onPressed: query.clear,
              child: const Icon(Icons.close),
            ),
    ),
  );
}

class _SettingsResults extends StatelessWidget {
  final List<_Found> found;
  final ValueChanged<_Found> onOpen;
  const _SettingsResults({required this.found, required this.onOpen});

  @override
  Widget build(BuildContext context) => ListView(
    keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
    padding: EdgeInsets.only(
      bottom: AppDesign.spaceLg + MediaQuery.viewInsetsOf(context).bottom,
    ),
    children: [
      if (found.isEmpty)
        const Padding(
          padding: AppDesign.panelPadding,
          child: ConsoleText('No setting found', tone: ConsoleTextTone.muted),
        ),
      if (found.isNotEmpty)
        ConsoleSections(
          children: [
            for (final entry in found)
              _ResultRow(
                name: entry.row,
                place: entry.link == null
                    ? _pathOf(entry)
                    : entry.link!.place ?? '',
                onTap: () => onOpen(entry),
              ),
          ],
        ),
    ],
  );
}

/// A setting that was found, with the page it is on under it.
class _ResultRow extends StatelessWidget {
  final String name, place;
  final VoidCallback onTap;
  const _ResultRow({
    required this.name,
    required this.place,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: place.isEmpty ? name : '$name, $place',
    onTap: onTap,
    excludeSemantics: true,
    child: InkWell(
      onTap: onTap,
      child: ConsolePreferenceRow(
        label: name,
        description: place.isEmpty ? null : place,
        inset: AppDesign.spaceLg,
        minHeight: ConsoleLinkRow.heightOf(context),
        trailing: const SizedBox.shrink(),
      ),
    ),
  );
}

/// The row to show after a search, until it has been shown.
class _SettingsTarget extends InheritedNotifier<ValueNotifier<String?>> {
  const _SettingsTarget({required super.notifier, required super.child});

  static ValueNotifier<String?>? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_SettingsTarget>()?.notifier;
}

/// Scrolls to its row and lights it up when search opened it.
class _Findable extends StatefulWidget {
  final String label;

  final Widget child;
  const _Findable({required this.label, required this.child});

  @override
  State<_Findable> createState() => _FindableState();
}

class _FindableState extends State<_Findable>
    with SingleTickerProviderStateMixin {
  late final _light = AnimationController(
    vsync: this,
    duration: const Duration(seconds: 2),
    value: 1,
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final target = _SettingsTarget.of(context);
    if (target?.value != widget.label) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || target!.value != widget.label) return;
      target.value = null;
      // A tall group starts at the top.
      const title = AppDesign.spaceMd;
      final room =
          (Scrollable.maybeOf(context)?.position.viewportDimension ?? 0) -
          context.size!.height;
      Scrollable.ensureVisible(
        context,
        alignment: room > title * 3 || room == 0 ? .3 : title / room,
      );
      _light.forward(from: 0);
    });
  }

  @override
  void dispose() {
    _light.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _light,
    child: widget.child,
    builder: (context, child) => Stack(
      clipBehavior: Clip.none,
      fit: StackFit.passthrough,
      children: [
        child!,
        Positioned(
          left: 0,
          right: 0,
          top: 0,
          bottom: 0,
          child: IgnorePointer(
            child: DecoratedBox(
              decoration: BoxDecoration(
                borderRadius: AppDesign.radius,
                border: Border.all(
                  width: 2,
                  color: ConsolePalette.of(context).accent.withValues(
                    alpha: 1 - Curves.easeInQuint.transform(_light.value),
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    ),
  );
}
