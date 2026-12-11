import 'package:shared_preferences/shared_preferences.dart';

/// Central place for all API base URLs and endpoint builders.
/// [baseUrl] is chosen by the user in the server settings dialog and
/// persisted; a build-time default can be set with
/// `--dart-define=SERVER_URL=http://192.168.1.10:8000`.
class ApiConstants {
  ApiConstants._();

  static const String _prefsKey = 'server_url';
  static String _baseUrl = normalizeUrl(
    const String.fromEnvironment('SERVER_URL'),
  );

  static String get baseUrl => _baseUrl;
  static bool get hasServer => _baseUrl.isNotEmpty;

  /// Loads the saved server URL; call once before `runApp`.
  static Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    final saved = prefs.getString(_prefsKey);
    if (saved != null && saved.isNotEmpty) _baseUrl = saved;
  }

  static Future<void> setBaseUrl(String url) async {
    _baseUrl = normalizeUrl(url);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_prefsKey, _baseUrl);
  }

  /// Adds `http://` when no scheme is given and strips trailing slashes, so
  /// `192.168.1.10:8000/` becomes `http://192.168.1.10:8000`.
  static String normalizeUrl(String url) {
    var u = url.trim();
    if (u.isEmpty) return u;
    if (!u.contains('://')) u = 'http://$u';
    while (u.endsWith('/')) {
      u = u.substring(0, u.length - 1);
    }
    return u;
  }

  static const String mediaPrefix = '/media';
  static const String logsPrefix = '/logs';
  static const String facesPrefix = '/faces';

  // ── Pagination defaults ────────────────────────────────────────────────
  static const int defaultPageSize = 50;

  // ── Endpoint builders ──────────────────────────────────────────────────

  /// `GET /media/?skip=&limit=&filter_type=`
  static String listMediaUrl({
    int skip = 0,
    int limit = defaultPageSize,
    String? filterType,
  }) {
    final base = '$baseUrl$mediaPrefix/?skip=$skip&limit=$limit';
    return filterType != null ? '$base&filter_type=$filterType' : base;
  }

  /// `GET /media/{filename}/thumbnail`
  static String thumbnailUrl(String filename) =>
      '$baseUrl$mediaPrefix/${Uri.encodeComponent(filename)}/thumbnail';

  /// `GET /media/{filename}/full`
  static String fullUrl(String filename) =>
      '$baseUrl$mediaPrefix/${Uri.encodeComponent(filename)}/full';

  /// `GET /media/{filename}/stream`
  static String streamUrl(String filename) =>
      '$baseUrl$mediaPrefix/${Uri.encodeComponent(filename)}/stream';

  /// `GET /logs/?limit=`
  static String logsUrl({int limit = 100}) =>
      '$baseUrl$logsPrefix/?limit=$limit';

  // ── Faces endpoints ────────────────────────────────────────────────────

  /// `GET /faces/persons`
  static String get personsUrl => '$baseUrl${facesPrefix}/persons';

  /// `GET /faces/person/{id}`
  static String personImagesUrl(int personId) =>
      '$baseUrl${facesPrefix}/person/$personId';

  /// `PUT /faces/person/{id}/name`
  static String personNameUrl(int personId) =>
      '$baseUrl${facesPrefix}/person/$personId/name';

  /// Returns thumbnail URL for a given absolute file_path returned by the server.
  /// The server stores paths like `/data/camera/IMG_xxx.jpg`; we extract the
  /// filename and build a media thumbnail URL.
  static String faceImageThumbnailUrl(String filePath) {
    final filename = filePath.split('/').last.split(r'\').last;
    return thumbnailUrl(filename);
  }

  /// Full-resolution URL for a face source image.
  static String faceImageFullUrl(String filePath) {
    final filename = filePath.split('/').last.split(r'\').last;
    return fullUrl(filename);
  }
}
