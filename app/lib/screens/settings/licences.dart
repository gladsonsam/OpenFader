part of '../settings.dart';

/// Written by scripts/licences.py: our licence, and the parts that Flutter
/// does not know about.
Stream<LicenseEntry> _ownLicences() async* {
  final list = await rootBundle.loadString(
    'assets/licences/licences.txt',
    cache: false,
  );
  for (final part in list.split('\n${'-' * 80}\n')) {
    final end = part.indexOf('\n\n');
    if (end < 0) continue;
    yield LicenseEntryWithLineBreaks(
      part.substring(0, end).split('\n'),
      part.substring(end + 2),
    );
  }
}

/// The licences of each part, ours first.
Future<List<(String, List<LicenseEntry>)>> _allLicences() async {
  final parts = <String, List<LicenseEntry>>{};
  for (final licences in [_ownLicences(), LicenseRegistry.licenses]) {
    await for (final licence in licences) {
      for (final name in licence.packages) {
        (parts[name] ??= []).add(licence);
      }
    }
  }
  final own = parts.keys.first;
  final names = parts.keys.skip(1).toList()
    ..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
  return [
    for (final name in [own, ...names]) (name, parts[name]!),
  ];
}

class _Licences extends StatefulWidget {
  const _Licences();

  @override
  State<_Licences> createState() => _LicencesState();
}

class _LicencesState extends State<_Licences> {
  static const _height = AppDesign.touchTarget * 14;
  late final _parts = _allLicences();

  void _open(String name, List<LicenseEntry> licences) {
    final lines = [
      for (final licence in licences)
        for (final (index, line) in licence.paragraphs.indexed)
          (line, index == 0),
    ];
    showConsoleDialog<void>(
      context,
      builder: (context) => ConsoleToolPanel(
        title: name,
        height: _height,
        children: [
          Flexible(
            child: ConsoleMoreBelow(
              child: ListView.builder(
                padding: EdgeInsets.zero,
                itemCount: lines.length,
                itemBuilder: (context, index) {
                  final (line, first) = lines[index];
                  return Padding(
                    padding: EdgeInsets.only(
                      left: line.indent > 0 ? AppDesign.spaceMd : 0,
                      top: first && index > 0 ? AppDesign.spaceXl : 0,
                      bottom: AppDesign.spaceSm,
                    ),
                    child: ConsoleText(line.text),
                  );
                },
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _line((String, List<LicenseEntry>) part) {
    final (name, licences) = part;
    // Ours have the short name of the licence behind them.
    final split = name.endsWith(')') ? name.indexOf(' (') : -1;
    return ConsoleFormLine(
      split < 0 ? name : name.substring(0, split),
      value: split < 0 ? '' : name.substring(split + 2, name.length - 1),
      icon: Icons.chevron_right,
      onPressed: (_) => _open(name, licences),
    );
  }

  @override
  Widget build(BuildContext context) => FutureBuilder(
    future: _parts,
    builder: (context, loaded) {
      final parts = loaded.data ?? const [];
      return ConsoleToolPanel(
        title: 'Licences & credits',
        height: _height,
        busy: loaded.connectionState != ConnectionState.done,
        children: [
          Flexible(
            child: ConsoleMoreBelow(
              child: ListView.builder(
                padding: EdgeInsets.zero,
                itemCount: parts.length + 1,
                itemBuilder: (context, index) => index > 0
                    ? _line(parts[index - 1])
                    : Padding(
                        padding: const EdgeInsets.only(
                          bottom: AppDesign.spaceMd,
                        ),
                        child: ConsoleText(
                          'OpenFader is free and open source, under the GNU General Public License, version 3 or later.\n\n'
                          'Interface typeface: Barlow. Toolbar symbols and the OpenFader logo are vector artwork.'
                          '${_hasPlugins ? '\n\nVST is a registered trademark of Steinberg Media Technologies GmbH.' : ''}'
                          '${loaded.hasError ? '\n\nThe list of licences could not be read.' : ''}',
                        ),
                      ),
              ),
            ),
          ),
        ],
      );
    },
  );
}
