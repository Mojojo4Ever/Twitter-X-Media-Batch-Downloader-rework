//! The parts of X's GraphQL responses that the app reads. Field names are X's.
//!
//! Every field may be missing or of another type: see [`super::loose`]. Users
//! and posts carry most fields twice, in a newer place and in `legacy`; the
//! parser prefers the newer one.

use super::loose::{Count, Dict, Filled, Flag, List, Nested, Obj, Present, Text, Values};
use serde::Deserialize;

/// A user lookup's response (`UserByScreenName`, `UserByRestId`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UserBody {
    pub data: Obj<UserData>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UserData {
    pub user: Obj<UserResults>,
}

/// `data.user.result` of a user lookup, and each `user_results.result`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct User {
    /// `"UserUnavailable"` for suspended or deleted accounts.
    pub __typename: Text,
    pub rest_id: Text,
    pub is_blue_verified: Flag,
    pub profile_image_shape: Text,
    pub core: Obj<UserCore>,
    pub avatar: Obj<Avatar>,
    pub location: Obj<Location>,
    pub privacy: Obj<Privacy>,
    pub verification: Obj<Verification>,
    pub verification_info: Obj<VerificationInfo>,
    /// Non-empty for business accounts.
    pub business_account: Filled,
    pub highlights_info: Obj<HighlightsInfo>,
    pub dm_permissions: Obj<DmPermissions>,
    pub media_permissions: Obj<MediaPermissions>,
    pub legacy: Obj<UserLegacy>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UserCore {
    pub screen_name: Text,
    pub name: Text,
    pub created_at: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Avatar {
    pub image_url: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Location {
    pub location: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Privacy {
    pub protected: Flag,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Verification {
    pub verified: Flag,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct VerificationInfo {
    pub is_identity_verified: Flag,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct HighlightsInfo {
    pub highlighted_tweets: Count,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct DmPermissions {
    pub can_dm: Flag,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct MediaPermissions {
    pub can_media_tag: Flag,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UserLegacy {
    pub screen_name: Text,
    pub name: Text,
    pub description: Text,
    pub location: Text,
    pub url: Text,
    pub entities: Obj<UserEntities>,
    pub created_at: Text,
    pub profile_banner_url: Text,
    pub profile_image_url_https: Text,
    pub followers_count: Count,
    pub friends_count: Count,
    pub statuses_count: Count,
    pub media_count: Count,
    pub listed_count: Count,
    pub favourites_count: Count,
    pub protected: Flag,
    pub verified: Flag,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UserEntities {
    /// The profile's website.
    pub url: Obj<UrlEntity>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UrlEntity {
    pub urls: List<ExpandedUrl>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ExpandedUrl {
    pub expanded_url: Text,
}

/// A timeline's `instructions`, in order.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Instruction {
    pub r#type: Text,
    /// `TimelineAddEntries`.
    pub entries: List<Entry>,
    /// `TimelinePinEntry` and `TimelineReplaceEntry`.
    pub entry: Obj<Entry>,
    /// `TimelineAddToModule`.
    #[serde(rename = "moduleItems")]
    pub module_items: List<ModuleItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub content: Obj<Content>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Content {
    /// Set on ads.
    #[serde(rename = "promotedMetadata")]
    pub promoted_metadata: Present,
    /// `TimelineTimelineItem`, `TimelineTimelineModule` or `TimelineTimelineCursor`.
    #[serde(rename = "entryType")]
    pub entry_type: Text,
    #[serde(rename = "itemContent")]
    pub item_content: Obj<ItemContent>,
    /// A module's posts, such as a conversation.
    pub items: List<ModuleItem>,
    /// `Top` or `Bottom`; the bottom cursor fetches the next page.
    #[serde(rename = "cursorType")]
    pub cursor_type: Text,
    pub value: Text,
}

/// A post in a module. X puts its content in either place.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ModuleItem {
    pub content: Obj<Wrapped>,
    pub item: Obj<Wrapped>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Wrapped {
    #[serde(rename = "itemContent")]
    pub item_content: Obj<ItemContent>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ItemContent {
    /// `TimelineTweet` for posts.
    #[serde(rename = "itemType")]
    pub item_type: Text,
    pub tweet_results: Obj<TweetResults>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TweetResults {
    pub result: Nested<Tweet>,
}

/// A post.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Tweet {
    /// `"TweetWithVisibilityResults"` when the post is in `tweet`.
    pub __typename: Text,
    pub tweet: Nested<Tweet>,
    pub rest_id: Text,
    pub core: Obj<TweetCore>,
    pub source: Text,
    pub is_translatable: Flag,
    pub views: Obj<Views>,
    pub edit_control: Obj<EditControl>,
    /// Posts longer than 280 characters keep their full text here.
    pub note_tweet: Obj<NoteTweet>,
    pub legacy: Obj<TweetLegacy>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TweetCore {
    pub user_results: Obj<UserResults>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct UserResults {
    pub result: Obj<User>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Views {
    pub count: Count,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EditControl {
    /// Milliseconds since 1970, as text.
    pub editable_until_msecs: Text,
    pub edits_remaining: Count,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NoteTweet {
    pub note_tweet_results: Obj<NoteTweetResults>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NoteTweetResults {
    pub result: Obj<NoteTweetText>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NoteTweetText {
    pub text: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TweetLegacy {
    pub id_str: Text,
    pub full_text: Text,
    pub lang: Text,
    pub created_at: Text,
    pub source: Text,
    pub possibly_sensitive: Flag,
    pub is_quote_status: Flag,
    pub conversation_id_str: Text,
    pub in_reply_to_status_id_str: Text,
    pub favorite_count: Count,
    pub retweet_count: Count,
    pub reply_count: Count,
    pub quote_count: Count,
    pub bookmark_count: Count,
    pub entities: Obj<TweetEntities>,
    /// All of a post's media; `entities.media` may hold only the first.
    pub extended_entities: Obj<ExtendedEntities>,
    /// Set when this post is a repost.
    pub retweeted_status_result: Obj<TweetResults>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TweetEntities {
    pub hashtags: List<Hashtag>,
    pub user_mentions: List<Mention>,
    pub media: List<Media>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ExtendedEntities {
    pub media: List<Media>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Hashtag {
    pub text: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Mention {
    pub screen_name: Text,
}

/// A photo, video or GIF.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Media {
    /// `photo`, `video` or `animated_gif`.
    pub r#type: Text,
    pub id_str: Text,
    pub media_key: Text,
    /// The photo, or a video's poster image.
    pub media_url_https: Text,
    pub expanded_url: Text,
    pub display_url: Text,
    pub ext_media_availability: Obj<Availability>,
    pub additional_media_info: Obj<AdditionalMediaInfo>,
    pub original_info: Obj<OriginalInfo>,
    pub ext_alt_text: Text,
    /// By size name, such as `large` or `thumb`.
    pub sizes: Dict<Size>,
    pub video_info: Obj<VideoInfo>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Availability {
    pub status: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct AdditionalMediaInfo {
    pub monetizable: Flag,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct OriginalInfo {
    pub width: Count,
    pub height: Count,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Size {
    pub w: Count,
    pub h: Count,
    pub resize: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct VideoInfo {
    pub aspect_ratio: Values,
    pub duration_millis: Count,
    pub variants: List<Variant>,
}

/// One encoding of a video: an MP4 at a bitrate, or an HLS playlist.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Variant {
    pub url: Text,
    pub content_type: Text,
    pub bitrate: Count,
}

/// A response's `errors`, which X sends with or without `data`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Errors {
    pub errors: List<Error>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Error {
    pub message: Text,
    /// Such as 88 for a rate limit; only numbers count.
    pub code: Count,
    /// `"Server"` for errors on X's side.
    pub source: Text,
}
